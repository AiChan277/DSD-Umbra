//! Shadow-puppet optics, penumbra blur (Gaussian and exact disk), coloured
//! puppet transmittance accumulation, diffuser screen image formation, and
//! hand-held puppet shake (`SPEC_STAGE_PAGE.md` §3–4; M6-04, M6-05).

use glam::{Mat3, Vec2, Vec3};
use umbra_core::scene::LightKind;

use crate::eval::{EvaluatedDiffuser, EvaluatedLight};
use crate::noise;
use crate::optics;

/// Shadow edge blur quality mode (`SPEC_STAGE_PAGE.md` §3.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PenumbraMode {
    /// Separable Gaussian using `sigma_eq = sqrt((r_p / 2)^2 + sigma_d^2)`.
    Gaussian,
    /// 64-sample Vogel disk gather of radius `r_p`, followed by diffuser Gaussian `sigma_d`.
    ExactDisk,
}

/// Parameters for one lamp-to-screen optical setup for a single layer.
#[derive(Debug, Clone, Copy)]
pub struct LampShadowGeom {
    /// Distance from lamp to puppet along lamp-to-screen axis (cm).
    pub a_cm: f32,
    /// Distance from puppet to diffuser screen (cm).
    pub b_cm: f32,
    /// Shadow magnification factor `M`.
    pub magnification: f32,
    /// Penumbra radius on the screen (cm).
    pub penumbra_radius_cm: f32,
    /// Equivalent Gaussian sigma including diffuser scattering (cm).
    pub sigma_eq_cm: f32,
}

/// Compute shadow geometry (`a`, `b`, `M`, `r_p`, `sigma_eq`) for one lamp, layer, and diffuser.
/// Returns `None` if the layer lies behind the lamp (`a <= 0`) or behind the screen (`b < 0`).
#[must_use]
pub fn compute_lamp_shadow_geom(
    light: &EvaluatedLight,
    layer_pos_cm: Vec3,
    diffuser_pos_cm: Vec3,
    diffuser_sigma_cm: f32,
) -> Option<LampShadowGeom> {
    let to_screen = diffuser_pos_cm - light.position_cm;
    let d_ls = to_screen.length();
    if d_ls <= 1e-4 {
        return None;
    }
    let axis = to_screen / d_ls;
    let a = (layer_pos_cm - light.position_cm).dot(axis);
    let b = d_ls - a;
    if a <= 0.0 || b < 0.0 {
        return None;
    }
    let (m, r_p) = match light.light.kind {
        LightKind::Directional => {
            (1.0, optics::penumbra_radius_directional(light.angular_diameter_deg, b))
        }
        LightKind::Point | LightKind::Spot => {
            let m = optics::magnification(a, b)?;
            let r_p = optics::penumbra_radius(2.0 * light.radius_cm, a, b)?;
            (m, r_p)
        }
        LightKind::Area => {
            let m = optics::magnification(a, b)?;
            let d = 0.5 * (light.area_size_cm[0] + light.area_size_cm[1]);
            let r_p = optics::penumbra_radius(d, a, b)?;
            (m, r_p)
        }
    };
    let sigma_eq_cm = optics::equivalent_sigma(r_p, diffuser_sigma_cm.max(0.0));
    Some(LampShadowGeom {
        a_cm: a,
        b_cm: b,
        magnification: m,
        penumbra_radius_cm: r_p,
        sigma_eq_cm,
    })
}

/// Build the inverse homography mapping diffuser screen pixels `(dx, dy)` to puppet source
/// pixels `(sx, sy)` under projection by `M` about the lamp axis intersection on the screen.
#[must_use]
pub fn shadow_inverse_homography(
    magnification: f32,
    lamp_screen_uv: Vec2,
    layer_center_uv: Vec2,
    layer_size_cm: [f32; 2],
    screen_size_cm: [f32; 2],
    src_dims: [u32; 2],
    dst_dims: [u32; 2],
) -> Mat3 {
    let [src_w, src_h] = src_dims;
    let [dst_w, dst_h] = dst_dims;
    let m = magnification.max(1e-4);
    let lamp_px = Vec2::new(lamp_screen_uv.x * dst_w as f32, lamp_screen_uv.y * dst_h as f32);
    let ctr_px = Vec2::new(layer_center_uv.x * dst_w as f32, layer_center_uv.y * dst_h as f32);
    let proj_ctr = lamp_px + (ctr_px - lamp_px) * m;
    let sw_px = (layer_size_cm[0] / screen_size_cm[0].max(1e-4)) * dst_w as f32 * m;
    let sh_px = (layer_size_cm[1] / screen_size_cm[1].max(1e-4)) * dst_h as f32 * m;
    let scale_x = src_w as f32 / sw_px.max(1e-4);
    let scale_y = src_h as f32 / sh_px.max(1e-4);
    let off_x = 0.5 * src_w as f32 - proj_ctr.x * scale_x;
    let off_y = 0.5 * src_h as f32 - proj_ctr.y * scale_y;
    Mat3::from_cols(
        Vec3::new(scale_x, 0.0, 0.0),
        Vec3::new(0.0, scale_y, 0.0),
        Vec3::new(off_x, off_y, 1.0),
    )
}

/// Deterministic hand-held puppet shake offset `(dx_cm, dy_cm, rot_deg)` (`M6-05`).
#[must_use]
pub fn puppet_hand_shake(
    seconds: f32,
    amplitude_cm: f32,
    rotation_deg: f32,
    frequency_hz: f32,
    seed: u32,
) -> (f32, f32, f32) {
    let t = seconds * frequency_hz;
    let dx = amplitude_cm * noise::fbm(t, 3, seed);
    let dy = amplitude_cm * noise::fbm(t, 3, seed.wrapping_add(11));
    let rz = rotation_deg * noise::fbm(t, 3, seed.wrapping_add(23));
    (dx, dy, rz)
}

/// Convert premultiplied puppet RGBA into a transmittance sample `(T_puppet, occ)` for
/// front-to-back accumulation (`SPEC_STAGE_PAGE.md` §3.6).
#[must_use]
pub fn puppet_to_transmittance(src: &[[f32; 4]], translucency: f32) -> Vec<[f32; 4]> {
    let tr = translucency.clamp(0.0, 1.0);
    src.iter()
        .map(|px| {
            let occ = px[3].clamp(0.0, 1.0);
            if occ <= 1e-6 {
                [1.0, 1.0, 1.0, 0.0]
            } else {
                let r = (px[0] / occ).clamp(0.0, 1.0) * tr;
                let g = (px[1] / occ).clamp(0.0, 1.0) * tr;
                let b = (px[2] / occ).clamp(0.0, 1.0) * tr;
                [r, g, b, occ]
            }
        })
        .collect()
}

/// Accumulate one penumbra-blurred layer transmittance `(T_puppet, occ)` front-to-back into `acc`
/// (`rgb = product(1 - occ + occ * T_puppet)`, `a = 1.0` so `shadow_screen.wgsl` passes `acc.rgb`
/// directly).
pub fn accumulate_layer_transmittance(acc: &mut [[f32; 4]], layer_t_occ: &[[f32; 4]]) {
    for (dst, src) in acc.iter_mut().zip(layer_t_occ.iter()) {
        let occ = src[3].clamp(0.0, 1.0);
        dst[0] *= 1.0 - occ + occ * src[0].clamp(0.0, 1.0);
        dst[1] *= 1.0 - occ + occ * src[1].clamp(0.0, 1.0);
        dst[2] *= 1.0 - occ + occ * src[2].clamp(0.0, 1.0);
        dst[3] = 1.0;
    }
}

/// Separable 1D Gaussian blur CPU twin of `shaders/stage/penumbra_blur.wgsl`.
#[must_use]
pub fn penumbra_blur_1d_cpu(
    src: &[[f32; 4]],
    w: u32,
    h: u32,
    sigma_px: f32,
    dir: [i32; 2],
) -> Vec<[f32; 4]> {
    if sigma_px < 0.3 {
        return src.to_vec();
    }
    let r = ((3.0 * sigma_px).ceil() as i32).min(256);
    let wi = w as i32;
    let hi = h as i32;
    let inv2s2 = 1.0 / (2.0 * sigma_px * sigma_px);
    let mut out = vec![[0.0_f32; 4]; src.len()];
    for y in 0..hi {
        for x in 0..wi {
            let mut acc = [0.0_f32; 4];
            let mut wsum = 0.0_f32;
            for i in -r..=r {
                let wt = (-((i * i) as f32) * inv2s2).exp();
                let sx = (x + dir[0] * i).clamp(0, wi - 1) as usize;
                let sy = (y + dir[1] * i).clamp(0, hi - 1) as usize;
                let p = src[sy * w as usize + sx];
                for c in 0..4 {
                    acc[c] += wt * p[c];
                }
                wsum += wt;
            }
            let idx = (y * wi + x) as usize;
            out[idx] = [acc[0] / wsum, acc[1] / wsum, acc[2] / wsum, acc[3] / wsum];
        }
    }
    out
}

/// Exact Vogel-disk gather CPU twin of `shaders/stage/penumbra_disk.wgsl`.
#[must_use]
pub fn penumbra_disk_cpu(
    src: &[[f32; 4]],
    w: u32,
    h: u32,
    radius_px: f32,
    samples: u32,
) -> Vec<[f32; 4]> {
    if radius_px < 0.3 {
        return src.to_vec();
    }
    let n = samples.clamp(16, 256) as i32;
    let golden = 2.399_963_2_f32;
    let wi = w as i32;
    let hi = h as i32;
    let load = |x: i32, y: i32| src[(y.clamp(0, hi - 1) * wi + x.clamp(0, wi - 1)) as usize];
    let sample_bilin = |px: f32, py: f32| -> [f32; 4] {
        let p_x = px - 0.5;
        let p_y = py - 0.5;
        let ix = p_x.floor() as i32;
        let iy = p_y.floor() as i32;
        let fx = p_x - ix as f32;
        let fy = p_y - iy as f32;
        let a = load(ix, iy);
        let b = load(ix + 1, iy);
        let c = load(ix, iy + 1);
        let d = load(ix + 1, iy + 1);
        let mut o = [0.0_f32; 4];
        for ch in 0..4 {
            let top = a[ch] + (b[ch] - a[ch]) * fx;
            let bot = c[ch] + (d[ch] - c[ch]) * fx;
            o[ch] = top + (bot - top) * fy;
        }
        o
    };
    let mut out = vec![[0.0_f32; 4]; src.len()];
    for y in 0..h {
        for x in 0..w {
            let cx = x as f32 + 0.5;
            let cy = y as f32 + 0.5;
            let mut acc = [0.0_f32; 4];
            for i in 0..n {
                let t = (i as f32 + 0.5) / n as f32;
                let rad = t.sqrt() * radius_px;
                let th = i as f32 * golden;
                let s = sample_bilin(cx + th.cos() * rad, cy + th.sin() * rad);
                for ch in 0..4 {
                    acc[ch] += s[ch];
                }
            }
            let inv = 1.0 / n as f32;
            out[(y * w + x) as usize] = [acc[0] * inv, acc[1] * inv, acc[2] * inv, acc[3] * inv];
        }
    }
    out
}

/// Apply either Gaussian equivalent blur or exact-disk + diffuser Gaussian blur.
#[must_use]
pub fn apply_penumbra_cpu(
    src: &[[f32; 4]],
    w: u32,
    h: u32,
    r_p_px: f32,
    sigma_d_px: f32,
    mode: PenumbraMode,
) -> Vec<[f32; 4]> {
    match mode {
        PenumbraMode::Gaussian => {
            let sig = optics::equivalent_sigma(r_p_px, sigma_d_px);
            let tmp = penumbra_blur_1d_cpu(src, w, h, sig, [1, 0]);
            penumbra_blur_1d_cpu(&tmp, w, h, sig, [0, 1])
        }
        PenumbraMode::ExactDisk => {
            let disk = penumbra_disk_cpu(src, w, h, r_p_px, 64);
            let tmp = penumbra_blur_1d_cpu(&disk, w, h, sigma_d_px, [1, 0]);
            penumbra_blur_1d_cpu(&tmp, w, h, sigma_d_px, [0, 1])
        }
    }
}

/// Match `hash2` in `shaders/common/noise.wgsl`.
#[inline]
fn hash2_01(x: u32, y: u32, seed: u32) -> f32 {
    let h = noise::hash_u32(x ^ noise::hash_u32(y ^ noise::hash_u32(seed)));
    ((h >> 8) as f32) * (1.0 / 16_777_216.0)
}

/// CPU twin of `shaders/stage/shadow_screen.wgsl` for one lamp.
#[must_use]
#[allow(clippy::too_many_arguments)]
pub fn shadow_screen_cpu(
    transmittance: &[[f32; 4]],
    w: u32,
    h: u32,
    lamp_uv: [f32; 2],
    lamp_dist_heights: f32,
    intensity: f32,
    lamp_rgb: [f32; 3],
    flicker_amount: f32,
    screen_transmittance: f32,
    weave_strength: f32,
    weave_freq: f32,
    seed: u32,
    seconds: f32,
    flicker_hz: f32,
    flicker_octaves: u32,
) -> Vec<[f32; 4]> {
    let aspect = w as f32 / h.max(1) as f32;
    let dl = lamp_dist_heights.max(1e-3);
    let flick =
        1.0 + flicker_amount * noise::fbm(seconds * flicker_hz, flicker_octaves as u8, seed + 17);
    let mut out = vec![[0.0_f32; 4]; (w * h) as usize];
    for y in 0..h {
        for x in 0..w {
            let uvx = (x as f32 + 0.5) / w as f32;
            let uvy = (y as f32 + 0.5) / h as f32;
            let dx = (uvx - lamp_uv[0]) * aspect;
            let dy = uvy - lamp_uv[1];
            let r2 = dx * dx + dy * dy + dl * dl;
            let cos_t = dl / r2.sqrt();
            let e = intensity * cos_t * cos_t * cos_t / (r2 / (dl * dl));
            let px = uvx * aspect * weave_freq;
            let py = uvy * weave_freq;
            let warp = 0.5 + 0.5 * (px * std::f32::consts::TAU).sin();
            let weft = 0.5 + 0.5 * (py * std::f32::consts::TAU).sin();
            let n = hash2_01(px.floor() as u32, py.floor() as u32, seed);
            let threads = (warp * weft) * 0.5 + warp.max(weft) * 0.5;
            let weave = 1.0 - weave_strength * (1.0 - (threads * 0.75 + n * 0.25));
            let t = transmittance[(y * w + x) as usize];
            let occ = t[3].clamp(0.0, 1.0);
            let k = e * flick * screen_transmittance * weave;
            out[(y * w + x) as usize] = [
                lamp_rgb[0] * k * ((1.0 - occ) + occ * t[0]),
                lamp_rgb[1] * k * ((1.0 - occ) + occ * t[1]),
                lamp_rgb[2] * k * ((1.0 - occ) + occ * t[2]),
                1.0,
            ];
        }
    }
    out
}

/// Convert correlated colour temperature (Kelvin) to normalised linear RGB tint (luminance 1.0)
/// using Tanner Helland's smooth Planckian approximation (good across 1500 K–15000 K).
#[must_use]
pub fn cct_to_linear_rgb(kelvin: f32) -> [f32; 3] {
    let t = (kelvin.clamp(1000.0, 40000.0)) / 100.0;
    let r =
        if t <= 66.0 { 1.0 } else { (1.292_936 * (t - 60.0).powf(-0.133_204_76)).clamp(0.0, 1.0) };
    let g = if t <= 66.0 {
        (0.390_081_58 * t.ln() - 0.631_841_4).clamp(0.0, 1.0)
    } else {
        (1.129_890_9 * (t - 60.0).powf(-0.075_514_85)).clamp(0.0, 1.0)
    };
    let b = if t >= 66.0 {
        1.0
    } else if t <= 19.0 {
        0.0
    } else {
        (0.543_206_8 * (t - 10.0).ln() - 1.196_254_1).clamp(0.0, 1.0)
    };
    // Approximate sRGB -> linear and normalize luminance to 1.0.
    let lr = r.powf(2.2);
    let lg = g.powf(2.2);
    let lb = b.powf(2.2);
    let lum = (0.2126 * lr + 0.7152 * lg + 0.0722 * lb).max(1e-4);
    [lr / lum, lg / lum, lb / lum]
}

/// Measure horizontal 10%–90% edge width (in pixels) across a monotonically rising step row.
#[must_use]
pub fn measure_edge_width_10_90(row: &[f32]) -> f32 {
    let find_x = |target: f32| -> f32 {
        for i in 1..row.len() {
            let a = row[i - 1];
            let b = row[i];
            if (a <= target && b >= target) || (a >= target && b <= target) {
                let d = b - a;
                let t = if d.abs() < 1e-8 { 0.0 } else { (target - a) / d };
                return (i - 1) as f32 + t;
            }
        }
        0.0
    };
    (find_x(0.9) - find_x(0.1)).abs()
}

/// Convenience helper returning screen weave frequency in threads per screen height.
#[must_use]
pub fn diffuser_weave_freq(diffuser: &EvaluatedDiffuser) -> f32 {
    (diffuser.size_cm[1] * 10.0) / diffuser.weave_pitch_mm.max(0.1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vg_stg_003_004_005_penumbra_and_magnification() {
        // VG-STG-003: a = 50, b = 20, D = 4 cm -> r_p = (4/2) * 20/50 = 0.8 cm.
        let r_p_cm = optics::penumbra_radius(4.0, 50.0, 20.0).unwrap_or(0.0);
        assert!((r_p_cm - 0.8).abs() < 1e-6);
        let sigma_d_cm = 0.3_f32;
        let sigma_eq_cm = optics::equivalent_sigma(r_p_cm, sigma_d_cm);
        let px_per_cm = 20.0_f32;
        let r_p_px = r_p_cm * px_per_cm;
        let sigma_d_px = sigma_d_cm * px_per_cm;
        let sigma_eq_px = sigma_eq_cm * px_per_cm;

        // Knife edge across 256 px wide row.
        let (w, h) = (256u32, 32u32);
        let mut edge = vec![[0.0, 0.0, 0.0, 1.0]; (w * h) as usize];
        for y in 0..h {
            for x in 128..w {
                edge[(y * w + x) as usize] = [1.0, 1.0, 1.0, 1.0];
            }
        }
        let g = apply_penumbra_cpu(&edge, w, h, r_p_px, sigma_d_px, PenumbraMode::Gaussian);
        let row_g: Vec<f32> = (0..w).map(|x| g[(16 * w + x) as usize][0]).collect();
        let w_g = measure_edge_width_10_90(&row_g);
        let expected = 2.0 * 1.2816 * sigma_eq_px;
        let rel_g = ((w_g - expected) / expected).abs();
        assert!(rel_g <= 0.02, "VG-STG-003: got {w_g} expected {expected} (rel {rel_g})");

        // VG-STG-005: exact disk vs Gaussian within 5%.
        let d = apply_penumbra_cpu(&edge, w, h, r_p_px, sigma_d_px, PenumbraMode::ExactDisk);
        let row_d: Vec<f32> = (0..w).map(|x| d[(16 * w + x) as usize][0]).collect();
        let w_d = measure_edge_width_10_90(&row_d);
        let rel_dg = ((w_d - w_g) / w_g).abs();
        assert!(rel_dg <= 0.05, "VG-STG-005: disk={w_d} gauss={w_g} (rel {rel_dg})");

        // VG-STG-004: magnification of 10 cm puppet at a=50, b=20 is 1.4x -> 14 cm.
        let m = optics::magnification(50.0, 20.0).unwrap_or(1.0);
        assert!(((10.0 * m) - 14.0).abs() < 1e-5);
    }

    #[test]
    fn colored_puppet_transmittance_and_shake_determinism() {
        let puppet = vec![[0.8, 0.2, 0.1, 1.0]; 4];
        let t = puppet_to_transmittance(&puppet, 0.5);
        let mut acc = vec![[1.0, 1.0, 1.0, 1.0]; 4];
        accumulate_layer_transmittance(&mut acc, &t);
        assert!((acc[0][0] - 0.4).abs() < 1e-6);
        assert!((acc[0][1] - 0.1).abs() < 1e-6);
        assert_eq!(
            puppet_hand_shake(1.25, 2.0, 3.0, 5.0, 42),
            puppet_hand_shake(1.25, 2.0, 3.0, 5.0, 42)
        );
    }
}
