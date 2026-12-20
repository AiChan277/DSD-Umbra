//! Full 9-step CPU reference renderer for Stage scenes (`SPEC_STAGE_PAGE.md` §12; M6-09).
//!
//! Computes deterministic cache keys, evaluates keyframes/parenting/expressions/flicker/shake,
//! renders shadow-casting layers through the diffuser screen, projects multiplane layers
//! back-to-front with mattes, DOF, and atmosphere fog, then runs god rays and bloom/halation.

use std::collections::BTreeMap;

use glam::Vec2;
use umbra_core::ids::{CurveId, MediaId};
use umbra_core::keyframe::Curve;
use umbra_core::scene::{Matte, StageScene};
use umbra_core::timeline::CompositeMode;

use crate::camera::{
    LayerFilter, apply_dof_cpu, layer_coc_px, layer_inverse_homography, project_layer_cpu,
    tan_half_fovy,
};
use crate::eval::{EvaluatedScene, evaluate_scene};
use crate::fog::{
    BloomSettings, FogSettings, GodRaySettings, apply_atmosphere_fog_cpu, apply_bloom_halation_cpu,
    apply_god_rays_cpu,
};
use crate::keying::{
    KeyerSettings, apply_keyer_cpu, combine_mask, difference_matte, luma_band_matte,
    rasterize_bezier_mask,
};
use crate::optics;
use crate::puppet::{rasterize_puppet, sample_wayang_puppet};
use crate::shadow::{
    PenumbraMode, accumulate_layer_transmittance, apply_penumbra_cpu, cct_to_linear_rgb,
    compute_lamp_shadow_geom, diffuser_weave_freq, puppet_to_transmittance,
    shadow_inverse_homography, shadow_screen_cpu,
};

/// Deterministic FNV-1a 64-bit cache key for a Stage clip render (`M6-09`, `EMAD 4.1`).
#[must_use]
pub fn stage_cache_key(
    scene: &StageScene,
    curves: &BTreeMap<CurveId, Curve>,
    frame: f64,
    fps: f64,
    width: u32,
    height: u32,
) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325_u64;
    let feed = |h: &mut u64, bytes: &[u8]| {
        for &b in bytes {
            *h ^= u64::from(b);
            *h = h.wrapping_mul(0x0100_0000_01b3);
        }
    };
    feed(&mut h, &width.to_le_bytes());
    feed(&mut h, &height.to_le_bytes());
    feed(&mut h, &frame.to_bits().to_le_bytes());
    feed(&mut h, &fps.to_bits().to_le_bytes());
    if let Ok(ron_s) = ron::ser::to_string(scene) {
        feed(&mut h, ron_s.as_bytes());
    }
    for (cid, curve) in curves {
        feed(&mut h, cid.0.to_string().as_bytes());
        feed(&mut h, &curve.eval(frame).to_bits().to_le_bytes());
        if let Some(ref expr) = curve.expression {
            feed(&mut h, expr.as_bytes());
        }
    }
    h
}

/// Deterministic fallback source image when a Stage layer has `media: None`.
/// Names starting with `"puppet"` or `"wayang"` rasterize the articulated wayang figure
/// centered inside a `256x256` canvas (cached once via `OnceLock`).
#[must_use]
pub fn default_layer_rgba(name: &str, width: u32, height: u32) -> Vec<[f32; 4]> {
    let low = name.to_ascii_lowercase();
    if low.starts_with("puppet") || low.starts_with("wayang") {
        static WAYANG_256: std::sync::OnceLock<Vec<[f32; 4]>> = std::sync::OnceLock::new();
        let cached = WAYANG_256.get_or_init(|| {
            rasterize_puppet(&sample_wayang_puppet(), 256, 256)
                .unwrap_or_else(|_| vec![[0.0; 4]; 256 * 256])
        });
        if width == 256 && height == 256 {
            return cached.clone();
        }
        let mut out = vec![[0.0_f32; 4]; (width * height) as usize];
        for y in 0..height {
            let sy = ((u64::from(y) * 256) / u64::from(height.max(1))) as usize;
            for x in 0..width {
                let sx = ((u64::from(x) * 256) / u64::from(width.max(1))) as usize;
                out[(y * width + x) as usize] = cached[sy * 256 + sx];
            }
        }
        return out;
    }
    let mut hash = 2_166_136_261_u32;
    for b in name.bytes() {
        hash ^= u32::from(b);
        hash = hash.wrapping_mul(16_777_619);
    }
    let r0 = 0.25 + 0.55 * ((hash & 0xff) as f32 / 255.0);
    let g0 = 0.25 + 0.55 * (((hash >> 8) & 0xff) as f32 / 255.0);
    let b0 = 0.25 + 0.55 * (((hash >> 16) & 0xff) as f32 / 255.0);
    let mut out = vec![[0.0_f32; 4]; (width * height) as usize];
    for y in 0..height {
        let vy = y as f32 / height.max(1) as f32;
        for x in 0..width {
            let ux = x as f32 / width.max(1) as f32;
            let k = 0.75 + 0.25 * (1.0 - vy);
            let border = if ux < 0.03 || ux > 0.97 || vy < 0.03 || vy > 0.97 { 1.2 } else { 1.0 };
            out[(y * width + x) as usize] =
                [r0 * k * border, g0 * k * border, b0 * k * border, 1.0];
        }
    }
    out
}

/// Optional resolver callback providing premultiplied linear `RGBA32F` pixels for a `MediaId`.
pub type MediaResolver<'a> = dyn Fn(MediaId) -> Option<(u32, u32, Vec<[f32; 4]>)> + 'a;

/// Render the diffuser screen output from evaluated shadow-casting layers and lights.
#[must_use]
pub fn render_diffuser_cpu(
    ev: &EvaluatedScene,
    w: u32,
    h: u32,
    resolver: &MediaResolver<'_>,
) -> Option<Vec<[f32; 4]>> {
    let df = ev.diffuser.as_ref()?;
    if ev.lights.is_empty() {
        return Some(vec![[0.0, 0.0, 0.0, 1.0]; (w * h) as usize]);
    }
    let df_pos = df.world.w_axis.truncate();
    let mut sum = vec![[0.0_f32, 0.0, 0.0, 1.0]; (w * h) as usize];
    let weave_freq = diffuser_weave_freq(df);

    for light in &ev.lights {
        let mut acc_t = vec![[1.0_f32, 1.0, 1.0, 1.0]; (w * h) as usize];
        if light.casts_shadows {
            for layer in &ev.layers {
                if !layer.casts_shadow {
                    continue;
                }
                let l_pos = layer.world.w_axis.truncate();
                let Some(geom) =
                    compute_lamp_shadow_geom(light, l_pos, df_pos, df.scatter_sigma_cm)
                else {
                    continue;
                };
                let (sw, sh, src_rgba) = layer
                    .media
                    .and_then(resolver)
                    .unwrap_or_else(|| (256, 256, default_layer_rgba(&layer.name, 256, 256)));
                let t_occ = puppet_to_transmittance(&src_rgba, 0.35);
                let lamp_uv = Vec2::new(
                    0.5 + (light.position_cm.x - df_pos.x) / df.size_cm[0].max(1e-4),
                    0.5 - (light.position_cm.y - df_pos.y) / df.size_cm[1].max(1e-4),
                );
                let layer_uv = Vec2::new(
                    0.5 + (l_pos.x - df_pos.x) / df.size_cm[0].max(1e-4),
                    0.5 - (l_pos.y - df_pos.y) / df.size_cm[1].max(1e-4),
                );
                let inv_h = shadow_inverse_homography(
                    geom.magnification,
                    lamp_uv,
                    layer_uv,
                    layer.size_cm,
                    df.size_cm,
                    [sw, sh],
                    [w, h],
                );
                let projected =
                    project_layer_cpu(&t_occ, sw, sh, w, h, inv_h, LayerFilter::Bilinear);
                let px_per_cm = w as f32 / df.size_cm[0].max(1e-4);
                let blurred = apply_penumbra_cpu(
                    &projected,
                    w,
                    h,
                    geom.penumbra_radius_cm * px_per_cm,
                    df.scatter_sigma_cm * px_per_cm,
                    PenumbraMode::Gaussian,
                );
                accumulate_layer_transmittance(&mut acc_t, &blurred);
            }
        }
        let lamp_uv = [
            0.5 + (light.position_cm.x - df_pos.x) / df.size_cm[0].max(1e-4),
            0.5 - (light.position_cm.y - df_pos.y) / df.size_cm[1].max(1e-4),
        ];
        let lamp_dist_h = (df_pos - light.position_cm).length() / df.size_cm[1].max(1e-4);
        let cct = cct_to_linear_rgb(light.temperature_k);
        let lamp_rgb =
            [cct[0] * light.gel_rgb[0], cct[1] * light.gel_rgb[1], cct[2] * light.gel_rgb[2]];
        let img = shadow_screen_cpu(
            &acc_t,
            w,
            h,
            lamp_uv,
            lamp_dist_h,
            light.intensity,
            lamp_rgb,
            0.0, // A6-14: eval::evaluate_scene already scaled light.intensity by flicker.
            df.transmittance,
            df.weave_strength,
            weave_freq,
            df.seed,
            ev.seconds,
            light.light.flicker.frequency_hz,
            u32::from(light.light.flicker.octaves),
        );
        for i in 0..sum.len() {
            sum[i][0] += img[i][0];
            sum[i][1] += img[i][1];
            sum[i][2] += img[i][2];
            sum[i][3] = 1.0;
        }
    }
    Some(sum)
}

/// Apply a layer's mattes (`Chroma`, `Luma`, `Difference`, `Bezier`).
fn apply_layer_mattes(
    mut img: Vec<[f32; 4]>,
    w: u32,
    h: u32,
    mattes: &[Matte],
    resolver: &MediaResolver<'_>,
) -> Vec<[f32; 4]> {
    let mut bez_acc: Option<Vec<f32>> = None;
    for m in mattes {
        match m {
            Matte::Chroma { key_rgb, tolerance, softness, spill, spill_method } => {
                let ks = KeyerSettings {
                    key_rgb: *key_rgb,
                    is_luma: false,
                    tol_in: *tolerance,
                    tol_out: tolerance + softness,
                    spill_amount: *spill,
                    spill_method: *spill_method,
                    ..KeyerSettings::default()
                };
                img = apply_keyer_cpu(&img, &ks);
            }
            Matte::Luma { low, high, softness, invert } => {
                for px in &mut img {
                    let a = px[3].max(1e-6);
                    let m = luma_band_matte(
                        [px[0] / a, px[1] / a, px[2] / a],
                        *low,
                        *high,
                        *softness,
                        *invert,
                        [0.2126, 0.7152, 0.0722],
                    );
                    for c in px.iter_mut() {
                        *c *= m;
                    }
                }
            }
            Matte::Difference { clean_plate, threshold, softness } => {
                if let Some((pw, ph, plate)) = resolver(*clean_plate)
                    && pw == w
                    && ph == h
                {
                    for (px, pl) in img.iter_mut().zip(plate.iter()) {
                        let a = px[3].max(1e-6);
                        let m = difference_matte(
                            [px[0] / a, px[1] / a, px[2] / a],
                            [pl[0], pl[1], pl[2]],
                            *threshold,
                            *softness,
                        );
                        for c in px.iter_mut() {
                            *c *= m;
                        }
                    }
                }
            }
            Matte::Bezier { points, feather_px, invert, mode } => {
                let cov = rasterize_bezier_mask(points, w, h, *feather_px, *invert);
                if let Some(ref mut acc) = bez_acc {
                    combine_mask(acc, &cov, *mode);
                } else {
                    bez_acc = Some(cov);
                }
            }
        }
    }
    if let Some(mask) = bez_acc {
        for (px, &m) in img.iter_mut().zip(mask.iter()) {
            for c in px.iter_mut() {
                *c *= m;
            }
        }
    }
    img
}

/// Composite premultiplied `fg` over `bg` using `opacity` and `mode`.
pub fn composite_over_cpu(bg: &mut [[f32; 4]], fg: &[[f32; 4]], opacity: f32, mode: CompositeMode) {
    let op = opacity.clamp(0.0, 1.0);
    for (d, s) in bg.iter_mut().zip(fg.iter()) {
        let sa = (s[3] * op).clamp(0.0, 1.0);
        if sa <= 1e-7 {
            continue;
        }
        let inv = 1.0 - sa;
        if mode == CompositeMode::Add {
            d[0] += s[0] * op;
            d[1] += s[1] * op;
            d[2] += s[2] * op;
            d[3] = (d[3] + sa * (1.0 - d[3])).clamp(0.0, 1.0);
        } else {
            d[0] = s[0] * op + d[0] * inv;
            d[1] = s[1] * op + d[1] * inv;
            d[2] = s[2] * op + d[2] * inv;
            d[3] = (sa + d[3] * inv).clamp(0.0, 1.0);
        }
    }
}

/// Render a [`StageScene`] at `(frame, fps)` to premultiplied scene-linear `RGBA32F` (`w x h`).
pub fn render_stage_scene_cpu(
    scene: &StageScene,
    curves: &BTreeMap<CurveId, Curve>,
    frame: f64,
    fps: f64,
    out_w: u32,
    out_h: u32,
    resolver: &MediaResolver<'_>,
) -> Result<Vec<[f32; 4]>, String> {
    let ev = evaluate_scene(scene, curves, frame, fps);
    if !ev.rigs.is_empty() {
        return Err("Unsupported: 2D Rig deformation (M7-01)".into());
    }
    let Some(ref cam) = ev.camera else {
        return Ok(vec![[0.0, 0.0, 0.0, 1.0]; (out_w * out_h) as usize]);
    };

    let mut frame_buf = vec![[0.0_f32, 0.0, 0.0, 1.0]; (out_w * out_h) as usize];
    let diffuser_cam_z =
        ev.diffuser.as_ref().map(|df| cam.view.transform_point3(df.world.w_axis.truncate()).z);
    if let Some(screen_img) = render_diffuser_cpu(&ev, out_w, out_h, resolver) {
        composite_over_cpu(&mut frame_buf, &screen_img, 1.0, CompositeMode::Normal);
    }

    let tan_fy = tan_half_fovy(cam.focal_length_mm, cam.sensor_width_mm, out_w, out_h);
    let atm = ev.atmosphere.first();

    for layer in &ev.layers {
        // In audience-side shadow-theatre view, layers behind the opaque diffuser only cast shadows.
        if let Some(df_z) = diffuser_cam_z
            && layer.camera_z < df_z
        {
            continue;
        }
        let Some(inv_h) =
            layer_inverse_homography(cam, layer.world, layer.size_cm, 256, 256, out_w, out_h)
        else {
            continue;
        };
        let (sw, sh, src_rgba) = layer
            .media
            .and_then(resolver)
            .unwrap_or_else(|| (256, 256, default_layer_rgba(&layer.name, 256, 256)));
        let inv_h_eff = if sw == 256 && sh == 256 {
            inv_h
        } else {
            layer_inverse_homography(cam, layer.world, layer.size_cm, sw, sh, out_w, out_h)
                .unwrap_or(inv_h)
        };
        let mut proj =
            project_layer_cpu(&src_rgba, sw, sh, out_w, out_h, inv_h_eff, LayerFilter::Bicubic);
        if !layer.mattes.is_empty() {
            proj = apply_layer_mattes(proj, out_w, out_h, &layer.mattes, resolver);
        }
        if cam.dof_enabled {
            let coc = layer_coc_px(cam, layer.camera_z, out_w);
            if coc >= 1.0 {
                let samples = ((coc * coc * 0.25).round() as u32).clamp(16, 128);
                proj = apply_dof_cpu(
                    &proj,
                    out_w,
                    out_h,
                    0.5 * coc,
                    None,
                    samples,
                    1.0,
                    0.0,
                    1.0,
                    0.0,
                );
            }
        }
        if let Some(a) = atm {
            let fog = FogSettings {
                rho0: a.density,
                height_falloff: a.height_falloff,
                ambient_rgb: a.color,
                anisotropy_g: a.anisotropy_g,
                ..FogSettings::default()
            };
            let depth = (-layer.camera_z).max(1.0);
            proj = apply_atmosphere_fog_cpu(&proj, out_w, out_h, &fog, depth, tan_fy);
        }
        composite_over_cpu(&mut frame_buf, &proj, layer.opacity, layer.composite);
    }

    // Flattened 3D layers (`SPEC_STAGE_PAGE.md` §9; M7-05..M7-07), depth-sorted back-to-front.
    if !ev.flat3d.is_empty() {
        let mut f3d_sorted: Vec<_> = ev
            .flat3d
            .iter()
            .map(|(id, world, spec)| {
                let cz = cam.view.transform_point3(world.w_axis.truncate()).z;
                (cz, id, *world, spec)
            })
            .collect();
        f3d_sorted.sort_by(|a, b| a.0.total_cmp(&b.0));
        let fcam = crate::flat3d::Flat3dCamera::from_stage_camera(cam, out_w, out_h);
        let mesh = crate::flat3d::cube_mesh(60.0);
        for (cz, _id, world, spec) in f3d_sorted {
            if let Some(df_z) = diffuser_cam_z
                && cz < df_z
            {
                continue;
            }
            let light_dir_view = ev
                .lights
                .first()
                .map(|l| {
                    let lv = cam.view.transform_point3(l.position_cm);
                    let ov = cam.view.transform_point3(world.w_axis.truncate());
                    (lv - ov).normalize_or(glam::Vec3::new(0.45, 0.65, 0.61)).to_array()
                })
                .unwrap_or([0.45, 0.65, 0.61]);
            let mat = crate::flat3d::Flat3dMaterial {
                style: spec.style,
                toon_bands: spec.toon_bands,
                light_dir_view,
                ..crate::flat3d::Flat3dMaterial::default()
            };
            let buf =
                crate::flat3d::rasterize_flat3d_cpu(&mesh, &[], world, &fcam, &mat, out_w, out_h);
            let mut img = if spec.outline_px > 0.0 && spec.outline_rgba[3] > 0.0 {
                let scaled_px = (spec.outline_px * (out_w as f32 / 1920.0)).max(1.0);
                crate::flat3d::apply_outline_cpu(
                    &buf,
                    scaled_px,
                    0.05,
                    0.25,
                    spec.outline_rgba[3],
                    [spec.outline_rgba[0], spec.outline_rgba[1], spec.outline_rgba[2]],
                )
            } else {
                buf.color
            };
            if let Some(a) = atm {
                let fog = FogSettings {
                    rho0: a.density,
                    height_falloff: a.height_falloff,
                    ambient_rgb: a.color,
                    anisotropy_g: a.anisotropy_g,
                    ..FogSettings::default()
                };
                img = apply_atmosphere_fog_cpu(&img, out_w, out_h, &fog, (-cz).max(1.0), tan_fy);
            }
            composite_over_cpu(&mut frame_buf, &img, 1.0, CompositeMode::Normal);
        }
    }

    if ev.atmosphere.iter().any(|a| a.god_rays) {
        let mut gr = GodRaySettings { enabled: true, ..GodRaySettings::default() };
        if let Some(l) = ev.lights.first()
            && let Some((pt, _)) =
                crate::camera::project_world_point(cam, l.position_cm, out_w, out_h)
        {
            gr.light_uv = [pt.x / out_w as f32, pt.y / out_h as f32];
        }
        frame_buf = apply_god_rays_cpu(&frame_buf, out_w, out_h, &gr);
    }
    if !scene.post.is_empty() {
        frame_buf = apply_bloom_halation_cpu(&frame_buf, out_w, out_h, &BloomSettings::default());
    }

    let _ = optics::equivalent_sigma(0.0, 0.0);
    Ok(frame_buf)
}
