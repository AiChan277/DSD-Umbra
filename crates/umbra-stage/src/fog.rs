//! Atmosphere, god rays, dual-filter bloom/halation CPU twins, and RON presets
//! (`SPEC_STAGE_PAGE.md` §6–7; M6-06).

use glam::Vec3;
use serde::{Deserialize, Serialize};

/// Parameters matching `shaders/stage/atmosphere_fog.wgsl`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct FogSettings {
    pub rho0: f32,
    pub height_falloff: f32,
    pub base_y_cm: f32,
    pub cam_y_cm: f32,
    pub ambient_rgb: [f32; 3],
    pub anisotropy_g: f32,
    pub sun_rgb: [f32; 3],
    pub sun_dir_view: [f32; 3],
}

impl Default for FogSettings {
    fn default() -> Self {
        Self {
            rho0: 0.0005,
            height_falloff: 0.005,
            base_y_cm: 0.0,
            cam_y_cm: 120.0,
            ambient_rgb: [0.55, 0.68, 0.9],
            anisotropy_g: 0.6,
            sun_rgb: [1.0, 0.85, 0.65],
            sun_dir_view: [0.2, 0.35, -0.915],
        }
    }
}

/// Parameters matching `shaders/stage/god_rays.wgsl`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct GodRaySettings {
    pub enabled: bool,
    pub light_uv: [f32; 2],
    pub samples: u32,
    pub density: f32,
    pub decay: f32,
    pub weight: f32,
    pub exposure: f32,
    pub threshold: f32,
    pub tint_rgb: [f32; 3],
}

impl Default for GodRaySettings {
    fn default() -> Self {
        Self {
            enabled: false,
            light_uv: [0.5, 0.2],
            samples: 96,
            density: 0.9,
            decay: 0.97,
            weight: 0.05,
            exposure: 0.3,
            threshold: 0.8,
            tint_rgb: [1.0, 0.92, 0.78],
        }
    }
}

/// Parameters matching `shaders/stage/bloom.wgsl`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct BloomSettings {
    pub threshold: f32,
    pub knee: f32,
    pub intensity: f32,
    pub halation_tint: [f32; 3],
    pub halation_amount: f32,
    pub mips: u32,
}

impl Default for BloomSettings {
    fn default() -> Self {
        Self {
            threshold: 1.0,
            knee: 0.5,
            intensity: 0.15,
            halation_tint: [1.0, 0.35, 0.1],
            halation_amount: 0.0,
            mips: 6,
        }
    }
}

/// Anime atmosphere preset stored as RON in `assets/stage_presets/` (`SPEC_STAGE 7.2`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AtmospherePreset {
    pub name: String,
    pub fog: FogSettings,
    pub god_rays: GodRaySettings,
    pub bloom: BloomSettings,
}

impl AtmospherePreset {
    pub fn from_ron_str(s: &str) -> Result<Self, String> {
        ron::from_str(s).map_err(|e| format!("atmosphere preset parse failed: {e}"))
    }
}

#[inline]
fn hg_exact(cos_t: f32, g: f32) -> f32 {
    let g2 = g * g;
    let d = (1.0 + g2 - 2.0 * g * cos_t).max(1e-4);
    (1.0 - g2) / (12.566_371 * d * d.sqrt())
}

/// Compute per-pixel fog transmittance `T` matching `shaders/stage/atmosphere_fog.wgsl`.
#[must_use]
pub fn fog_transmittance_px(
    x: u32,
    y: u32,
    w: u32,
    h: u32,
    fog: &FogSettings,
    depth_cm: f32,
    tan_half_fovy: f32,
) -> (f32, [f32; 3]) {
    let aspect = w as f32 / h.max(1) as f32;
    let ndc_x = ((x as f32 + 0.5) / w as f32) * 2.0 - 1.0;
    let ndc_y = ((y as f32 + 0.5) / h as f32) * 2.0 - 1.0;
    let v = Vec3::new(ndc_x * tan_half_fovy * aspect, -ndc_y * tan_half_fovy, -1.0).normalize();
    let d = depth_cm / (-v.z).max(1e-4);
    let k = fog.height_falloff.max(1e-8);
    let base = fog.rho0 * (-k * (fog.cam_y_cm - fog.base_y_cm)).exp();
    let kv = k * v.y * d;
    let tau = if kv.abs() < 1e-2 {
        base * d * (1.0 - kv * (0.5 - kv * (0.166_666_67 - kv * 0.041_666_668)))
    } else {
        base * (1.0 - (-kv).exp()) / (k * v.y)
    };
    let t = (-tau.max(0.0)).exp();
    let sun_dir = Vec3::from_array(fog.sun_dir_view);
    let phase = hg_exact(v.dot(sun_dir), fog.anisotropy_g);
    let k_in = 1.0 - t;
    let inscatter = [
        k_in * (fog.ambient_rgb[0] + fog.sun_rgb[0] * phase * 12.566_371),
        k_in * (fog.ambient_rgb[1] + fog.sun_rgb[1] * phase * 12.566_371),
        k_in * (fog.ambient_rgb[2] + fog.sun_rgb[2] * phase * 12.566_371),
    ];
    (t, inscatter)
}

/// CPU twin of `shaders/stage/atmosphere_fog.wgsl`.
#[must_use]
pub fn apply_atmosphere_fog_cpu(
    src: &[[f32; 4]],
    w: u32,
    h: u32,
    fog: &FogSettings,
    depth_cm: f32,
    tan_half_fovy: f32,
) -> Vec<[f32; 4]> {
    let mut out = vec![[0.0_f32; 4]; src.len()];
    for y in 0..h {
        for x in 0..w {
            let (t, ins) = fog_transmittance_px(x, y, w, h, fog, depth_cm, tan_half_fovy);
            let idx = (y * w + x) as usize;
            let px = src[idx];
            out[idx] = [
                px[0] * t + ins[0] * px[3],
                px[1] * t + ins[1] * px[3],
                px[2] * t + ins[2] * px[3],
                px[3],
            ];
        }
    }
    out
}

#[inline]
fn load_c(src: &[[f32; 4]], w: i32, h: i32, x: i32, y: i32) -> [f32; 4] {
    src[(y.clamp(0, h - 1) * w + x.clamp(0, w - 1)) as usize]
}

fn sample_bilin(src: &[[f32; 4]], w: u32, h: u32, px: f32, py: f32) -> [f32; 4] {
    let p_x = px - 0.5;
    let p_y = py - 0.5;
    let ix = p_x.floor() as i32;
    let iy = p_y.floor() as i32;
    let fx = p_x - ix as f32;
    let fy = p_y - iy as f32;
    let (wi, hi) = (w as i32, h as i32);
    let a = load_c(src, wi, hi, ix, iy);
    let b = load_c(src, wi, hi, ix + 1, iy);
    let c = load_c(src, wi, hi, ix, iy + 1);
    let d = load_c(src, wi, hi, ix + 1, iy + 1);
    let mut o = [0.0_f32; 4];
    for ch in 0..4 {
        let top = a[ch] + (b[ch] - a[ch]) * fx;
        let bot = c[ch] + (d[ch] - c[ch]) * fx;
        o[ch] = top + (bot - top) * fy;
    }
    o
}

/// CPU twin of `shaders/stage/god_rays.wgsl`.
#[must_use]
pub fn apply_god_rays_cpu(src: &[[f32; 4]], w: u32, h: u32, gr: &GodRaySettings) -> Vec<[f32; 4]> {
    if !gr.enabled {
        return src.to_vec();
    }
    let lx = gr.light_uv[0] * w as f32;
    let ly = gr.light_uv[1] * h as f32;
    let n = gr.samples.clamp(1, 256) as i32;
    let mut out = vec![[0.0_f32; 4]; src.len()];
    for y in 0..h {
        for x in 0..w {
            let mut px = x as f32 + 0.5;
            let mut py = y as f32 + 0.5;
            let sx = (px - lx) / n as f32 * gr.density;
            let sy = (py - ly) / n as f32 * gr.density;
            let mut illum = 1.0_f32;
            let mut acc = [0.0_f32; 3];
            for _ in 0..n {
                px -= sx;
                py -= sy;
                let s = sample_bilin(src, w, h, px, py);
                for ch in 0..3 {
                    acc[ch] += (s[ch] - gr.threshold).max(0.0) * illum * gr.weight;
                }
                illum *= gr.decay;
            }
            let idx = (y * w + x) as usize;
            let base = src[idx];
            out[idx] = [
                base[0] + acc[0] * gr.exposure * gr.tint_rgb[0],
                base[1] + acc[1] * gr.exposure * gr.tint_rgb[1],
                base[2] + acc[2] * gr.exposure * gr.tint_rgb[2],
                base[3],
            ];
        }
    }
    out
}

/// CPU twin of `shaders/stage/bloom.wgsl` (dual-filter pyramid + halation composite).
#[must_use]
pub fn apply_bloom_halation_cpu(
    src: &[[f32; 4]],
    w: u32,
    h: u32,
    bs: &BloomSettings,
) -> Vec<[f32; 4]> {
    let t = bs.threshold;
    let k = bs.knee.max(1e-4);
    let mut mips: Vec<(u32, u32, Vec<[f32; 4]>)> = Vec::new();
    let pre: Vec<[f32; 4]> = src
        .iter()
        .map(|c| {
            let b = c[0].max(c[1]).max(c[2]);
            let soft = (b - t + k).clamp(0.0, 2.0 * k);
            let contrib = (soft * soft / (4.0 * k)).max(b - t) / b.max(1e-5);
            let m = contrib.max(0.0);
            [c[0] * m, c[1] * m, c[2] * m, 1.0]
        })
        .collect();
    mips.push((w, h, pre));

    let levels = bs.mips.clamp(1, 6) as usize;
    for _ in 0..levels {
        let Some(&(pw, ph, ref prev)) = mips.last() else { break };
        if pw <= 2 || ph <= 2 {
            break;
        }
        let nw = (pw / 2).max(1);
        let nh = (ph / 2).max(1);
        let mut down = vec![[0.0_f32; 4]; (nw * nh) as usize];
        for y in 0..nh {
            for x in 0..nw {
                let px = (x as f32 + 0.5) * 2.0;
                let py = (y as f32 + 0.5) * 2.0;
                let s = |ox: f32, oy: f32| sample_bilin(prev, pw, ph, px + ox, py + oy);
                let a = s(-2.0, -2.0);
                let b = s(0.0, -2.0);
                let c = s(2.0, -2.0);
                let d = s(-2.0, 0.0);
                let e = s(0.0, 0.0);
                let f = s(2.0, 0.0);
                let g = s(-2.0, 2.0);
                let hh = s(0.0, 2.0);
                let ii = s(2.0, 2.0);
                let j = s(-1.0, -1.0);
                let kk = s(1.0, -1.0);
                let l = s(-1.0, 1.0);
                let m = s(1.0, 1.0);
                let mut o = [0.0_f32; 4];
                for ch in 0..3 {
                    o[ch] = e[ch] * 0.125
                        + (a[ch] + c[ch] + g[ch] + ii[ch]) * 0.03125
                        + (b[ch] + d[ch] + f[ch] + hh[ch]) * 0.0625
                        + (j[ch] + kk[ch] + l[ch] + m[ch]) * 0.125;
                }
                o[3] = 1.0;
                down[(y * nw + x) as usize] = o;
            }
        }
        mips.push((nw, nh, down));
    }

    for lvl in (0..(mips.len() - 1)).rev() {
        let (sw, sh, ref small) = mips[lvl + 1].clone();
        let (lw, lh, ref mut large) = mips[lvl];
        for y in 0..lh {
            for x in 0..lw {
                let px = (x as f32 + 0.5) * 0.5;
                let py = (y as f32 + 0.5) * 0.5;
                let s = |ox: f32, oy: f32| sample_bilin(small, sw, sh, px + ox, py + oy);
                let p0 = s(-1.0, -1.0);
                let p1 = s(0.0, -1.0);
                let p2 = s(1.0, -1.0);
                let p3 = s(-1.0, 0.0);
                let p4 = s(0.0, 0.0);
                let p5 = s(1.0, 0.0);
                let p6 = s(-1.0, 1.0);
                let p7 = s(0.0, 1.0);
                let p8 = s(1.0, 1.0);
                let dst = &mut large[(y * lw + x) as usize];
                for ch in 0..3 {
                    let up = (p0[ch]
                        + p2[ch]
                        + p6[ch]
                        + p8[ch]
                        + (p1[ch] + p3[ch] + p5[ch] + p7[ch]) * 2.0
                        + p4[ch] * 4.0)
                        / 16.0;
                    dst[ch] += up;
                }
            }
        }
    }

    let bloom = &mips[0].2;
    let mut out = vec![[0.0_f32; 4]; src.len()];
    for i in 0..src.len() {
        let s = src[i];
        let bl = bloom[i];
        let h_mag = (bl[0] * 0.6 + bl[1] * 0.3 + bl[2] * 0.1) * bs.halation_amount;
        out[i] = [
            s[0] + bl[0] * bs.intensity + h_mag * bs.halation_tint[0],
            s[1] + bl[1] * bs.intensity + h_mag * bs.halation_tint[1],
            s[2] + bl[2] * bs.intensity + h_mag * bs.halation_tint[2],
            s[3],
        ];
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fog_transmittance_decreases_with_distance() {
        let f = FogSettings::default();
        let (t_near, _) = fog_transmittance_px(16, 16, 32, 32, &f, 50.0, 0.3);
        let (t_far, _) = fog_transmittance_px(16, 16, 32, 32, &f, 500.0, 0.3);
        assert!(t_far < t_near && t_near <= 1.0 && t_far > 0.0);
    }

    #[test]
    fn bloom_adds_energy_around_highlight() {
        let (w, h) = (32u32, 32u32);
        let mut src = vec![[0.1, 0.1, 0.1, 1.0]; (w * h) as usize];
        src[(16 * w + 16) as usize] = [6.0, 6.0, 6.0, 1.0];
        let bs = BloomSettings { halation_amount: 0.2, ..BloomSettings::default() };
        let out = apply_bloom_halation_cpu(&src, w, h, &bs);
        assert!(out[(16 * w + 17) as usize][0] > 0.1);
        assert!(out[(16 * w + 17) as usize][0] > out[(16 * w + 17) as usize][2]);
    }
}
