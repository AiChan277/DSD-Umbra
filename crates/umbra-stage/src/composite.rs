//! Composite page node evaluation (CPU reference matching `SPEC_COMPOSITE_PAGE.md`; M6-11).
//!
//! Evaluates all 29 `CompositeMode`s, Generators, Blur family, Colour, Transform/Crop/Resample,
//! Masks (Rect, Ellipse, Polygon, B-Spline, Wand), Matte (M6-07), Tracking transforms,
//! Warp (Grid, Displace), Particles (Emit/Force/Render), and `StageLayer`.
//! 3D nodes (`Plane3D`, `Camera3D`, `Light3D`, `Render3D`) landed partially in `M7-05` (`Render3D` uses a fixed cube; see `AUDIT-2026-12-20-report.md`).

use std::collections::{BTreeMap, HashMap};

use glam::{Mat3, Vec2, Vec3};
use umbra_core::composite::{CompGraph, CompNodeKind};
use umbra_core::ids::{CompNodeId, CurveId};
use umbra_core::keyframe::Curve;
use umbra_core::scene::StageScene;
use umbra_core::timeline::CompositeMode;

use crate::camera::{LayerFilter, project_layer_cpu};
use crate::fog::{BloomSettings, apply_bloom_halation_cpu};
use crate::keying::{KeyerSettings, apply_keyer_cpu, difference_matte, luma_band_matte};
use crate::noise;
use crate::render_cpu::render_stage_scene_cpu;
use crate::shadow::penumbra_blur_1d_cpu;

const LUMA_BT709: [f32; 3] = [0.2126, 0.7152, 0.0722];

#[inline]
fn lum3(c: [f32; 3]) -> f32 {
    c[0] * LUMA_BT709[0] + c[1] * LUMA_BT709[1] + c[2] * LUMA_BT709[2]
}

fn clip_color(mut o: [f32; 3]) -> [f32; 3] {
    let l = lum3(o);
    let n = o[0].min(o[1]).min(o[2]);
    let x = o[0].max(o[1]).max(o[2]);
    if n < 0.0 {
        let d = (l - n).max(1e-6);
        for c in &mut o {
            *c = l + (*c - l) * l / d;
        }
    }
    if x > 1.0 && l <= 1.0 {
        let d = (x - l).max(1e-6);
        for c in &mut o {
            *c = l + (*c - l) * (1.0 - l) / d;
        }
    }
    o
}

#[inline]
fn set_lum(c: [f32; 3], l: f32) -> [f32; 3] {
    let d = l - lum3(c);
    clip_color([c[0] + d, c[1] + d, c[2] + d])
}

#[inline]
fn sat_of(c: [f32; 3]) -> f32 {
    c[0].max(c[1]).max(c[2]) - c[0].min(c[1]).min(c[2])
}

#[inline]
fn set_sat(c: [f32; 3], s: f32) -> [f32; 3] {
    let mx = c[0].max(c[1]).max(c[2]);
    let mn = c[0].min(c[1]).min(c[2]);
    if mx - mn <= 1e-6 {
        [0.0; 3]
    } else {
        [(c[0] - mn) * s / (mx - mn), (c[1] - mn) * s / (mx - mn), (c[2] - mn) * s / (mx - mn)]
    }
}

#[inline]
fn hard_light_ch(b: f32, s: f32) -> f32 {
    if s <= 0.5 {
        b * 2.0 * s
    } else {
        let t = 2.0 * s - 1.0;
        b + t - b * t
    }
}

#[inline]
fn soft_light_ch(b: f32, s: f32) -> f32 {
    if s <= 0.5 {
        b - (1.0 - 2.0 * s) * b * (1.0 - b)
    } else {
        let d = if b <= 0.25 { ((16.0 * b - 12.0) * b + 4.0) * b } else { b.max(0.0).sqrt() };
        b + (2.0 * s - 1.0) * (d - b)
    }
}

#[inline]
fn dodge(b: f32, s: f32) -> f32 {
    if b <= 0.0 {
        0.0
    } else if s >= 1.0 {
        1.0
    } else {
        (b / (1.0 - s)).min(1.0)
    }
}

#[inline]
fn burn(b: f32, s: f32) -> f32 {
    if b >= 1.0 {
        1.0
    } else if s <= 0.0 {
        0.0
    } else {
        1.0 - ((1.0 - b) / s).min(1.0)
    }
}

/// Evaluate one pixel of any of the 29 `CompositeMode`s matching `shaders/compositing/blend_modes.wgsl`.
#[must_use]
pub fn blend_pixel_29(mode: CompositeMode, bg: [f32; 4], fg: [f32; 4], opacity: f32) -> [f32; 4] {
    let op = opacity.clamp(0.0, 1.0);
    if mode == CompositeMode::LumaMatte {
        let m = lum3([fg[0], fg[1], fg[2]]).clamp(0.0, 1.0) * op + (1.0 - op);
        return [bg[0] * m, bg[1] * m, bg[2] * m, bg[3] * m];
    }
    if mode == CompositeMode::AlphaMatte {
        let m = fg[3].clamp(0.0, 1.0) * op + (1.0 - op);
        return [bg[0] * m, bg[1] * m, bg[2] * m, bg[3] * m];
    }
    let sa = (fg[3] * op).clamp(0.0, 1.0);
    if sa <= 1e-7 {
        return bg;
    }
    let ba = bg[3].clamp(0.0, 1.0);
    let b = if ba > 1e-6 { [bg[0] / ba, bg[1] / ba, bg[2] / ba] } else { [0.0; 3] };
    let s = if fg[3] > 1e-6 { [fg[0] / fg[3], fg[1] / fg[3], fg[2] / fg[3]] } else { [0.0; 3] };
    let clamped = matches!(
        mode,
        CompositeMode::Screen
            | CompositeMode::Overlay
            | CompositeMode::SoftLight
            | CompositeMode::VividLight
            | CompositeMode::PinLight
            | CompositeMode::HardMix
            | CompositeMode::ColorDodge
            | CompositeMode::ColorBurn
            | CompositeMode::Exclusion
    );
    let (bu, su) = if clamped {
        (
            [b[0].clamp(0.0, 1.0), b[1].clamp(0.0, 1.0), b[2].clamp(0.0, 1.0)],
            [s[0].clamp(0.0, 1.0), s[1].clamp(0.0, 1.0), s[2].clamp(0.0, 1.0)],
        )
    } else {
        (b, s)
    };
    let mut r = match mode {
        CompositeMode::Normal => su,
        CompositeMode::Add | CompositeMode::LinearDodge => {
            [bu[0] + su[0], bu[1] + su[1], bu[2] + su[2]]
        }
        CompositeMode::Subtract => [bu[0] - su[0], bu[1] - su[1], bu[2] - su[2]],
        CompositeMode::Difference => {
            [(bu[0] - su[0]).abs(), (bu[1] - su[1]).abs(), (bu[2] - su[2]).abs()]
        }
        CompositeMode::Multiply => [bu[0] * su[0], bu[1] * su[1], bu[2] * su[2]],
        CompositeMode::Screen => [0, 1, 2].map(|i| bu[i] + su[i] - bu[i] * su[i]),
        CompositeMode::Overlay => [0, 1, 2].map(|i| hard_light_ch(su[i], bu[i])),
        CompositeMode::SoftLight => [0, 1, 2].map(|i| soft_light_ch(bu[i], su[i])),
        CompositeMode::HardLight => [0, 1, 2].map(|i| hard_light_ch(bu[i], su[i])),
        CompositeMode::VividLight => [0, 1, 2].map(|i| {
            if su[i] <= 0.5 { burn(bu[i], 2.0 * su[i]) } else { dodge(bu[i], 2.0 * su[i] - 1.0) }
        }),
        CompositeMode::LinearLight => [0, 1, 2].map(|i| bu[i] + 2.0 * su[i] - 1.0),
        CompositeMode::PinLight => [0, 1, 2].map(|i| {
            if su[i] <= 0.5 { bu[i].min(2.0 * su[i]) } else { bu[i].max(2.0 * su[i] - 1.0) }
        }),
        CompositeMode::HardMix => [0, 1, 2].map(|i| if bu[i] + su[i] >= 1.0 { 1.0 } else { 0.0 }),
        CompositeMode::Darken => [0, 1, 2].map(|i| bu[i].min(su[i])),
        CompositeMode::Lighten => [0, 1, 2].map(|i| bu[i].max(su[i])),
        CompositeMode::DarkerColor => {
            if lum3(su) < lum3(bu) {
                su
            } else {
                bu
            }
        }
        CompositeMode::LighterColor => {
            if lum3(su) > lum3(bu) {
                su
            } else {
                bu
            }
        }
        CompositeMode::ColorDodge => [0, 1, 2].map(|i| dodge(bu[i], su[i])),
        CompositeMode::ColorBurn => [0, 1, 2].map(|i| burn(bu[i], su[i])),
        CompositeMode::LinearBurn => [0, 1, 2].map(|i| bu[i] + su[i] - 1.0),
        CompositeMode::Exclusion => [0, 1, 2].map(|i| bu[i] + su[i] - 2.0 * bu[i] * su[i]),
        CompositeMode::Divide => [0, 1, 2].map(|i| bu[i] / su[i].max(1e-6)),
        CompositeMode::Hue => set_lum(set_sat(su, sat_of(bu)), lum3(bu)),
        CompositeMode::Saturation => set_lum(set_sat(bu, sat_of(su)), lum3(bu)),
        CompositeMode::Color => set_lum(su, lum3(bu)),
        CompositeMode::Luminosity => set_lum(bu, lum3(su)),
        CompositeMode::LumaMatte | CompositeMode::AlphaMatte => su,
    };
    if clamped {
        for i in 0..3 {
            r[i] += (b[i] - 1.0).max(0.0);
        }
    }
    let out_a = sa + ba * (1.0 - sa);
    let out_rgb =
        [0, 1, 2].map(|i| s[i] * sa * (1.0 - ba) + r[i] * sa * ba + b[i] * ba * (1.0 - sa));
    [out_rgb[0], out_rgb[1], out_rgb[2], out_a]
}

fn affine_inv(tx: f32, ty: f32, sx: f32, sy: f32, rot_deg: f32, w: u32, h: u32) -> Mat3 {
    let cx = 0.5 * w as f32;
    let cy = 0.5 * h as f32;
    let t_fwd = Mat3::from_translation(Vec2::new(cx + tx, cy + ty))
        * Mat3::from_angle(rot_deg.to_radians())
        * Mat3::from_scale(Vec2::new(sx.max(1e-3), sy.max(1e-3)))
        * Mat3::from_translation(Vec2::new(-cx, -cy));
    t_fwd.inverse()
}

fn point_in_poly(px: f32, py: f32, pts: &[[f32; 2]]) -> bool {
    let mut inside = false;
    let mut j = pts.len().saturating_sub(1);
    for i in 0..pts.len() {
        let [xi, yi] = pts[i];
        let [xj, yj] = pts[j];
        let hit = (yi > py) != (yj > py) && px < (xj - xi) * (py - yi) / (yj - yi) + xi;
        if hit {
            inside = !inside;
        }
        j = i;
    }
    inside
}

fn eval_feather(cov: Vec<f32>, w: u32, h: u32, feather_px: f32) -> Vec<[f32; 4]> {
    let rgba: Vec<[f32; 4]> = cov.iter().map(|&v| [v, v, v, v]).collect();
    if feather_px < 0.3 {
        rgba
    } else {
        let bx = penumbra_blur_1d_cpu(&rgba, w, h, feather_px, [1, 0]);
        penumbra_blur_1d_cpu(&bx, w, h, feather_px, [0, 1])
    }
}

fn sample_bilin(src: &[[f32; 4]], w: u32, h: u32, px: f32, py: f32) -> [f32; 4] {
    let wi = w as i32;
    let hi = h as i32;
    let load = |x: i32, y: i32| src[(y.clamp(0, hi - 1) * wi + x.clamp(0, wi - 1)) as usize];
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
    [0, 1, 2, 3].map(|ch| {
        let top = a[ch] + (b[ch] - a[ch]) * fx;
        let bot = c[ch] + (d[ch] - c[ch]) * fx;
        top + (bot - top) * fy
    })
}

/// Evaluate a [`CompGraph`] on CPU (`M6-11`), matching `composite_gpu::eval_comp_graph_gpu`.
#[allow(clippy::too_many_arguments)]
pub fn eval_comp_graph_cpu(
    graph: &CompGraph,
    clip_in: &[[f32; 4]],
    stages: &[StageScene],
    curves: &BTreeMap<CurveId, Curve>,
    frame: f64,
    fps: f64,
    w: u32,
    h: u32,
) -> Result<Vec<[f32; 4]>, String> {
    let order = graph.topo_order()?;
    let mut buffers = HashMap::<CompNodeId, Vec<[f32; 4]>>::new();
    let mut particle_state: Vec<(f32, f32, f32, f32, f32, [f32; 4])> = Vec::new();
    let seconds = (frame / fps.max(1e-6)) as f32;
    let blank = || vec![[0.0_f32, 0.0, 0.0, 0.0]; (w * h) as usize];

    for id in order {
        let Some(node) = graph.node(id) else { continue };
        let input = |port: u8| -> Vec<[f32; 4]> {
            graph
                .edges
                .iter()
                .find(|e| e.to == id && e.to_port == port)
                .and_then(|e| buffers.get(&e.from))
                .cloned()
                .unwrap_or_else(blank)
        };
        if node.bypassed {
            buffers.insert(id, input(0));
            continue;
        }
        let out = match &node.kind {
            CompNodeKind::Plane3D | CompNodeKind::Camera3D | CompNodeKind::Light3D => input(0),
            CompNodeKind::Render3D => {
                let view = glam::Mat4::from_translation(Vec3::new(0.0, 0.0, -200.0));
                let fcam =
                    crate::flat3d::Flat3dCamera::orthographic(120.0, 90.0, 1.0, 1000.0, view);
                let mesh = crate::flat3d::cube_mesh(40.0);
                let model = glam::Mat4::from_rotation_y(0.45 + seconds * 0.1)
                    * glam::Mat4::from_rotation_x(0.35);
                let mat = crate::flat3d::Flat3dMaterial::default();
                let buf = crate::flat3d::rasterize_flat3d_cpu(&mesh, &[], model, &fcam, &mat, w, h);
                crate::flat3d::apply_outline_cpu(&buf, 1.0, 0.05, 0.25, 1.0, [0.0, 0.0, 0.0])
            }
            CompNodeKind::ClipIn => clip_in.to_vec(),
            CompNodeKind::ClipOut => input(0),
            CompNodeKind::Backdrop { rgba } => vec![*rgba; (w * h) as usize],
            CompNodeKind::NoiseField { scale, seed, contrast } => {
                let mut b = blank();
                let sc = scale.max(0.1);
                for y in 0..h {
                    for x in 0..w {
                        let nx = (x as f32 / w as f32) * sc;
                        let ny = (y as f32 / h as f32) * sc;
                        let v = 0.5 + 0.5 * noise::value_noise(nx + ny * 3.17, *seed);
                        let c = ((v - 0.5) * *contrast + 0.5).clamp(0.0, 1.0);
                        b[(y * w + x) as usize] = [c, c, c, 1.0];
                    }
                }
                b
            }
            CompNodeKind::Ramp { from, to, angle_deg } => {
                let (s, c) = angle_deg.to_radians().sin_cos();
                let mut b = blank();
                for y in 0..h {
                    let v = (y as f32 + 0.5) / h as f32;
                    for x in 0..w {
                        let u = (x as f32 + 0.5) / w as f32;
                        let t = ((u - 0.5) * c + (v - 0.5) * s + 0.5).clamp(0.0, 1.0);
                        b[(y * w + x) as usize] =
                            [0, 1, 2, 3].map(|i| from[i] + (to[i] - from[i]) * t);
                    }
                }
                b
            }
            CompNodeKind::Title { text, size_px, rgba } => {
                // Crisp deterministic rectangular title plaque matching text footprint width.
                let mut b = input(0);
                let tw = ((text.len().max(1) as f32) * size_px * 0.55).min(w as f32 * 0.9) as u32;
                let th = (*size_px as u32).clamp(4, h);
                let x0 = (w.saturating_sub(tw)) / 2;
                let y0 = (h.saturating_sub(th)) / 2;
                for y in y0..(y0 + th).min(h) {
                    for x in x0..(x0 + tw).min(w) {
                        if (x - x0) % 6 < 4 {
                            let d = &mut b[(y * w + x) as usize];
                            *d = blend_pixel_29(CompositeMode::Normal, *d, *rgba, 1.0);
                        }
                    }
                }
                b
            }
            CompNodeKind::SoftBlur { sigma_px } => {
                let src = input(0);
                let tmp = penumbra_blur_1d_cpu(&src, w, h, *sigma_px, [1, 0]);
                penumbra_blur_1d_cpu(&tmp, w, h, *sigma_px, [0, 1])
            }
            CompNodeKind::Glow { threshold, intensity } => {
                let src = input(0);
                let bs = BloomSettings {
                    threshold: *threshold,
                    intensity: *intensity,
                    ..BloomSettings::default()
                };
                apply_bloom_halation_cpu(&src, w, h, &bs)
            }
            CompNodeKind::MotionTrail { length_px, angle_deg } => {
                let src = input(0);
                let (sy, sx) = angle_deg.to_radians().sin_cos();
                let taps = 9i32;
                let mut b = blank();
                for y in 0..h {
                    for x in 0..w {
                        let mut acc = [0.0_f32; 4];
                        for t in 0..taps {
                            let f = (t as f32 / (taps - 1) as f32 - 0.5) * *length_px;
                            let s = sample_bilin(
                                &src,
                                w,
                                h,
                                x as f32 + 0.5 + sx * f,
                                y as f32 + 0.5 + sy * f,
                            );
                            for ch in 0..4 {
                                acc[ch] += s[ch];
                            }
                        }
                        let inv = 1.0 / taps as f32;
                        b[(y * w + x) as usize] = acc.map(|v| v * inv);
                    }
                }
                b
            }
            CompNodeKind::ToneAdjust { gain, gamma, offset, saturation } => input(0)
                .into_iter()
                .map(|p| {
                    let mut rgb = [0, 1, 2].map(|i| {
                        let v = (p[i] * gain[i] + offset[i]).max(0.0);
                        v.powf(1.0 / gamma[i].max(0.05))
                    });
                    let l = lum3(rgb);
                    for c in &mut rgb {
                        *c = l + (*c - l) * *saturation;
                    }
                    [rgb[0], rgb[1], rgb[2], p[3]]
                })
                .collect(),
            CompNodeKind::LayerMerge { mode, opacity } => {
                let bg = input(0);
                let fg = input(1);
                bg.iter()
                    .zip(fg.iter())
                    .map(|(&a, &b)| blend_pixel_29(*mode, a, b, *opacity))
                    .collect()
            }
            CompNodeKind::PlanarXf { translate, scale, rotate_deg } => {
                let src = input(0);
                let inv =
                    affine_inv(translate[0], translate[1], scale[0], scale[1], *rotate_deg, w, h);
                project_layer_cpu(&src, w, h, w, h, inv, LayerFilter::Bilinear)
            }
            CompNodeKind::CropRect { left, top, right, bottom } => {
                let src = input(0);
                let mut b = blank();
                let x0 = (left * w as f32) as u32;
                let x1 = ((1.0 - right) * w as f32) as u32;
                let y0 = (top * h as f32) as u32;
                let y1 = ((1.0 - bottom) * h as f32) as u32;
                for y in y0..y1.min(h) {
                    for x in x0..x1.min(w) {
                        b[(y * w + x) as usize] = src[(y * w + x) as usize];
                    }
                }
                b
            }
            CompNodeKind::Resample { width, height } => {
                let src = input(0);
                let rw = (*width).max(1);
                let rh = (*height).max(1);
                let mut small = vec![[0.0_f32; 4]; (rw * rh) as usize];
                for y in 0..rh {
                    for x in 0..rw {
                        let sx = (x as f32 + 0.5) * (w as f32 / rw as f32);
                        let sy = (y as f32 + 0.5) * (h as f32 / rh as f32);
                        small[(y * rw + x) as usize] = sample_bilin(&src, w, h, sx, sy);
                    }
                }
                let mut out_b = blank();
                for y in 0..h {
                    for x in 0..w {
                        let sx = (x as f32 + 0.5) * (rw as f32 / w as f32);
                        let sy = (y as f32 + 0.5) * (rh as f32 / h as f32);
                        out_b[(y * w + x) as usize] = sample_bilin(&small, rw, rh, sx, sy);
                    }
                }
                out_b
            }
            CompNodeKind::MaskRect { center, size, feather_px } => {
                let mut cov = vec![0.0_f32; (w * h) as usize];
                for y in 0..h {
                    let v = (y as f32 + 0.5) / h as f32;
                    for x in 0..w {
                        let u = (x as f32 + 0.5) / w as f32;
                        if (u - center[0]).abs() <= 0.5 * size[0]
                            && (v - center[1]).abs() <= 0.5 * size[1]
                        {
                            cov[(y * w + x) as usize] = 1.0;
                        }
                    }
                }
                eval_feather(cov, w, h, *feather_px)
            }
            CompNodeKind::MaskEllipse { center, radii, feather_px } => {
                let mut cov = vec![0.0_f32; (w * h) as usize];
                for y in 0..h {
                    let v = (y as f32 + 0.5) / h as f32;
                    for x in 0..w {
                        let u = (x as f32 + 0.5) / w as f32;
                        let dx = (u - center[0]) / radii[0].max(1e-4);
                        let dy = (v - center[1]) / radii[1].max(1e-4);
                        if dx * dx + dy * dy <= 1.0 {
                            cov[(y * w + x) as usize] = 1.0;
                        }
                    }
                }
                eval_feather(cov, w, h, *feather_px)
            }
            CompNodeKind::MaskPolygon { points, feather_px }
            | CompNodeKind::MaskBSpline { points, feather_px } => {
                let mut cov = vec![0.0_f32; (w * h) as usize];
                for y in 0..h {
                    let v = (y as f32 + 0.5) / h as f32;
                    for x in 0..w {
                        let u = (x as f32 + 0.5) / w as f32;
                        if point_in_poly(u, v, points) {
                            cov[(y * w + x) as usize] = 1.0;
                        }
                    }
                }
                eval_feather(cov, w, h, *feather_px)
            }
            CompNodeKind::MaskWand { seed_uv, tolerance } => {
                let src = input(0);
                let sx = ((seed_uv[0] * w as f32) as usize).min(w as usize - 1);
                let sy = ((seed_uv[1] * h as f32) as usize).min(h as usize - 1);
                let target = src[sy * w as usize + sx];
                let cov: Vec<f32> = src
                    .iter()
                    .map(|p| {
                        let d = (p[0] - target[0])
                            .abs()
                            .max((p[1] - target[1]).abs())
                            .max((p[2] - target[2]).abs());
                        if d <= *tolerance { 1.0 } else { 0.0 }
                    })
                    .collect();
                eval_feather(cov, w, h, 0.0)
            }
            CompNodeKind::ChromaMatte { key_rgb, tol_in, tol_out, spill, spill_method } => {
                let src = input(0);
                let ks = KeyerSettings {
                    key_rgb: *key_rgb,
                    is_luma: false,
                    tol_in: *tol_in,
                    tol_out: *tol_out,
                    spill_amount: *spill,
                    spill_method: *spill_method,
                    ..KeyerSettings::default()
                };
                apply_keyer_cpu(&src, &ks)
            }
            CompNodeKind::LumaMatte { low, high, soft, invert } => input(0)
                .into_iter()
                .map(|p| {
                    let a = p[3].max(1e-6);
                    let m = luma_band_matte(
                        [p[0] / a, p[1] / a, p[2] / a],
                        *low,
                        *high,
                        *soft,
                        *invert,
                        LUMA_BT709,
                    );
                    [p[0] * m, p[1] * m, p[2] * m, p[3] * m]
                })
                .collect(),
            CompNodeKind::DiffMatte { threshold, softness } => {
                let fg = input(0);
                let plate = input(1);
                fg.iter()
                    .zip(plate.iter())
                    .map(|(&p, &pl)| {
                        let m = difference_matte(
                            [p[0], p[1], p[2]],
                            [pl[0], pl[1], pl[2]],
                            *threshold,
                            *softness,
                        );
                        [p[0] * m, p[1] * m, p[2] * m, p[3] * m]
                    })
                    .collect()
            }
            CompNodeKind::PointTrack { offset_px } => {
                let src = input(0);
                let inv = affine_inv(offset_px[0], offset_px[1], 1.0, 1.0, 0.0, w, h);
                project_layer_cpu(&src, w, h, w, h, inv, LayerFilter::Bilinear)
            }
            CompNodeKind::PlanarTrack { scale, rotate_deg, translate_px } => {
                let src = input(0);
                let inv =
                    affine_inv(translate_px[0], translate_px[1], *scale, *scale, *rotate_deg, w, h);
                project_layer_cpu(&src, w, h, w, h, inv, LayerFilter::Bilinear)
            }
            CompNodeKind::GridWarp { cols, rows, strength } => {
                let src = input(0);
                let mut b = blank();
                let fx_f = (*cols).max(1) as f32;
                let fy_f = (*rows).max(1) as f32;
                for y in 0..h {
                    let v = (y as f32 + 0.5) / h as f32;
                    for x in 0..w {
                        let u = (x as f32 + 0.5) / w as f32;
                        let du = (v * fy_f * std::f32::consts::TAU).sin() * *strength * 0.05;
                        let dv = (u * fx_f * std::f32::consts::TAU).sin() * *strength * 0.05;
                        b[(y * w + x) as usize] =
                            sample_bilin(&src, w, h, (u + du) * w as f32, (v + dv) * h as f32);
                    }
                }
                b
            }
            CompNodeKind::DisplaceWarp { strength_px } => {
                let src = input(0);
                let map = input(1);
                let mut b = blank();
                for y in 0..h {
                    for x in 0..w {
                        let m = map[(y * w + x) as usize];
                        let d = (lum3([m[0], m[1], m[2]]) - 0.5) * *strength_px;
                        b[(y * w + x) as usize] =
                            sample_bilin(&src, w, h, x as f32 + 0.5 + d, y as f32 + 0.5 + d);
                    }
                }
                b
            }
            CompNodeKind::ParticleEmit { count, seed, size_px, color } => {
                particle_state.clear();
                for i in 0..(*count).min(2048) {
                    let px = (noise::hash_u32(seed.wrapping_add(i * 3)) as f32 / u32::MAX as f32)
                        * w as f32;
                    let py = (noise::hash_u32(seed.wrapping_add(i * 3 + 1)) as f32
                        / u32::MAX as f32)
                        * h as f32
                        * 0.5;
                    let vx = (noise::value_noise(i as f32 * 0.37, *seed)) * 12.0;
                    let vy = (noise::value_noise(i as f32 * 0.51, seed.wrapping_add(9))) * 6.0;
                    particle_state.push((px, py, vx, vy, *size_px, *color));
                }
                blank()
            }
            CompNodeKind::ParticleForce { gravity, wind, drag } => {
                let damp = (1.0 - drag.clamp(0.0, 0.99)).powf(seconds.max(0.0));
                for p in &mut particle_state {
                    p.0 += (p.2 + wind[0] * seconds) * seconds * damp
                        + 0.5 * gravity[0] * seconds * seconds;
                    p.1 += (p.3 + wind[1] * seconds) * seconds * damp
                        + 0.5 * gravity[1] * seconds * seconds;
                }
                input(0)
            }
            CompNodeKind::ParticleRender { opacity } => {
                let mut b = input(0);
                for &(px, py, _, _, sz, col) in &particle_state {
                    let r = sz.max(1.0);
                    let x0 = (px - r).floor().max(0.0) as u32;
                    let x1 = (px + r).ceil().min(w as f32 - 1.0) as u32;
                    let y0 = (py - r).floor().max(0.0) as u32;
                    let y1 = (py + r).ceil().min(h as f32 - 1.0) as u32;
                    for y in y0..=y1 {
                        for x in x0..=x1 {
                            if (x as f32 - px).hypot(y as f32 - py) <= r {
                                let d = &mut b[(y * w + x) as usize];
                                *d = blend_pixel_29(CompositeMode::Normal, *d, col, *opacity);
                            }
                        }
                    }
                }
                b
            }
            CompNodeKind::StageLayer { scene_root } => {
                let scene = scene_root
                    .and_then(|rid| stages.iter().find(|s| s.root == rid))
                    .or_else(|| stages.first());
                if let Some(sc) = scene {
                    render_stage_scene_cpu(sc, curves, frame, fps, w, h, &|_| None)?
                } else {
                    blank()
                }
            }
        };
        buffers.insert(id, out);
    }

    let out_id = graph
        .nodes
        .iter()
        .find(|n| n.kind == CompNodeKind::ClipOut)
        .map(|n| n.id)
        .or_else(|| graph.nodes.last().map(|n| n.id));
    Ok(out_id.and_then(|id| buffers.remove(&id)).unwrap_or_else(blank))
}

/// Convenience helper returning `Vec3::ZERO` if needed by callers linking `glam`.
#[must_use]
pub const fn comp_graph_version() -> u32 {
    let _ = Vec3::ZERO;
    1
}
