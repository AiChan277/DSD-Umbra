//! Multi-lamp coloured shadow-puppet rendering helpers and canonical presets
//! (`wayang_single_lamp`, `wayang_two_lamps_colored`; `SPEC_STAGE_PAGE.md` §3.5–3.6; M6-05).

use glam::Vec2;

use crate::noise;
use crate::optics;
use crate::puppet::{rasterize_puppet, sample_wayang_puppet};
use crate::shadow::{
    PenumbraMode, accumulate_layer_transmittance, apply_penumbra_cpu, cct_to_linear_rgb,
    puppet_hand_shake, puppet_to_transmittance, shadow_screen_cpu,
};

/// Render a deterministic two-lamp coloured wayang frame (warm 1800 K oil lamp with flicker
/// + cool 5600 K secondary lamp, translucent perforated leather puppet with hand-held shake).
pub fn render_two_lamp_wayang_cpu(
    width: u32,
    height: u32,
    frame: f64,
    fps: f64,
    seed: u32,
) -> Result<Vec<[f32; 4]>, String> {
    let seconds = (frame / fps.max(1e-6)) as f32;
    let mut puppet = sample_wayang_puppet();
    // Apply deterministic hand-held shake to root part and gentle rod sway to forearm.
    let (dx, dy, rz) = puppet_hand_shake(seconds, 6.0, 4.0, 3.0, seed);
    if let Some(root) = puppet.parts.first_mut() {
        root.position_px[0] = (width as f32 * 0.5) + dx;
        root.position_px[1] = (height as f32 * 0.56) + dy;
        root.angle_deg += rz;
    }
    if let Some(arm) = puppet.parts.get_mut(2) {
        arm.angle_deg += 14.0 * noise::fbm(seconds * 1.8, 2, seed.wrapping_add(55));
    }

    let rgba = rasterize_puppet(&puppet, width, height)?;
    let t_occ = puppet_to_transmittance(&rgba, 0.45);

    // Lamp A: classic 1800 K blencong oil lamp on left, soft flicker + jitter, closer (wider penumbra).
    let flick_a = noise::flicker(seconds, 0.18, 7.0, 3, seed);
    let jx_a = 0.015 * noise::fbm(seconds * 7.0, 3, seed.wrapping_add(1));
    let jy_a = 0.015 * noise::fbm(seconds * 7.0, 3, seed.wrapping_add(2));
    let rp_a = optics::penumbra_radius(3.0, 45.0, 25.0).unwrap_or(0.8) * (width as f32 / 120.0);
    let sd_px = 0.3 * (width as f32 / 120.0);
    let blurred_a = apply_penumbra_cpu(&t_occ, width, height, rp_a, sd_px, PenumbraMode::Gaussian);
    let mut acc_a = vec![[1.0_f32, 1.0, 1.0, 1.0]; (width * height) as usize];
    accumulate_layer_transmittance(&mut acc_a, &blurred_a);
    let rgb_a = cct_to_linear_rgb(1800.0);
    let img_a = shadow_screen_cpu(
        &acc_a,
        width,
        height,
        [0.34 + jx_a, 0.48 + jy_a],
        1.1,
        1.35 * flick_a,
        rgb_a,
        0.0, // A6-14: intensity already multiplied by flick_a above.
        0.55,
        0.04,
        24.0,
        seed,
        seconds,
        7.0,
        3,
    );

    // Lamp B: cooler 5600 K secondary lamp on right, smaller emitter (sharper shadow).
    let rp_b = optics::penumbra_radius(1.2, 70.0, 10.0).unwrap_or(0.1) * (width as f32 / 120.0);
    let blurred_b = apply_penumbra_cpu(&t_occ, width, height, rp_b, sd_px, PenumbraMode::Gaussian);
    let mut acc_b = vec![[1.0_f32, 1.0, 1.0, 1.0]; (width * height) as usize];
    accumulate_layer_transmittance(&mut acc_b, &blurred_b);
    let rgb_b = cct_to_linear_rgb(5600.0);
    let img_b = shadow_screen_cpu(
        &acc_b,
        width,
        height,
        [0.68, 0.45],
        1.3,
        0.75,
        rgb_b,
        0.0,
        0.55,
        0.04,
        24.0,
        seed.wrapping_add(101),
        seconds,
        0.0,
        1,
    );

    let mut out = vec![[0.0_f32, 0.0, 0.0, 1.0]; (width * height) as usize];
    for i in 0..out.len() {
        out[i] =
            [img_a[i][0] + img_b[i][0], img_a[i][1] + img_b[i][1], img_a[i][2] + img_b[i][2], 1.0];
    }
    Ok(out)
}

/// Shift helper measuring centroid difference (px) of shadow luminance darkness between frames.
#[must_use]
pub fn shadow_centroid(img: &[[f32; 4]], width: u32, height: u32) -> Vec2 {
    let mut sx = 0.0_f64;
    let mut sy = 0.0_f64;
    let mut sw = 0.0_f64;
    for y in 0..height {
        for x in 0..width {
            let p = img[(y * width + x) as usize];
            let lum = 0.2126 * p[0] + 0.7152 * p[1] + 0.0722 * p[2];
            let w = f64::from((1.0 - lum).max(0.0));
            sx += w * f64::from(x as f32 + 0.5);
            sy += w * f64::from(y as f32 + 0.5);
            sw += w;
        }
    }
    if sw <= 1e-9 { Vec2::ZERO } else { Vec2::new((sx / sw) as f32, (sy / sw) as f32) }
}
