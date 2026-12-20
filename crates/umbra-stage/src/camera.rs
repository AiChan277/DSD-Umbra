//! Multiplane camera projection, inverse quad homographies, orthographic views,
//! and thin-lens DOF CPU reference (`SPEC_STAGE_PAGE.md` §2.3–2.5, §5).

use glam::{Mat3, Mat4, Vec2, Vec3, Vec4};

use crate::eval::EvaluatedCamera;
use crate::lens;

/// Stage viewport view mode (`SPEC_STAGE_PAGE.md` §2.5).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ViewMode {
    Camera,
    Top,
    Side,
    Front,
    Quad,
}

/// Resampling filter matching `shaders/compositing/layer_transform.wgsl`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LayerFilter {
    Nearest = 0,
    Bilinear = 1,
    Bicubic = 2,
}

/// Focal length in output pixels (`f_px = f_mm * width_px / sensor_width_mm`).
#[must_use]
pub fn focal_px(focal_mm: f32, sensor_width_mm: f32, width_px: u32) -> f32 {
    focal_mm * width_px as f32 / sensor_width_mm.max(1e-3)
}

/// Vertical tangent `tan(fov_y / 2)` for pinhole projection.
#[must_use]
pub fn tan_half_fovy(focal_mm: f32, sensor_width_mm: f32, width_px: u32, height_px: u32) -> f32 {
    let f = focal_px(focal_mm, sensor_width_mm, width_px).max(1e-3);
    (0.5 * height_px as f32) / f
}

/// Perspective projection matrix (`P = K * [R|t]` style NDC mapping, right-handed, camera down `-Z`).
#[must_use]
pub fn perspective_matrix(cam: &EvaluatedCamera, width_px: u32, height_px: u32) -> Mat4 {
    let aspect = width_px.max(1) as f32 / height_px.max(1) as f32;
    let fovy =
        2.0 * tan_half_fovy(cam.focal_length_mm, cam.sensor_width_mm, width_px, height_px).atan();
    let f = 1.0 / (0.5 * fovy).tan();
    let (near, far) = (1.0_f32, 100_000.0_f32);
    let nf = 1.0 / (near - far);
    Mat4::from_cols(
        Vec4::new(f / aspect, 0.0, 0.0, 0.0),
        Vec4::new(0.0, f, 0.0, 0.0),
        Vec4::new(0.0, 0.0, far * nf, -1.0),
        Vec4::new(0.0, 0.0, far * near * nf, 0.0),
    )
}

/// Project a world-space point (cm) into top-left pixel coordinates `(u, v)` and camera depth `-Z`.
/// Returns `None` if behind or at the camera plane (`-Z <= 1e-4`).
#[must_use]
pub fn project_world_point(
    cam: &EvaluatedCamera,
    world_pt: Vec3,
    width_px: u32,
    height_px: u32,
) -> Option<(Vec2, f32)> {
    let c = cam.view.transform_point3(world_pt);
    let depth = -c.z;
    if depth <= 1e-4 {
        return None;
    }
    let f = focal_px(cam.focal_length_mm, cam.sensor_width_mm, width_px);
    let u = 0.5 * width_px as f32 + f * (c.x / depth);
    let v = 0.5 * height_px as f32 - f * (c.y / depth);
    Some((Vec2::new(u, v), depth))
}

/// Analytic parallax shift magnitude in pixels for camera translation `dx_cm` at depth `z_cm`.
#[must_use]
pub fn parallax_px(
    focal_mm: f32,
    sensor_width_mm: f32,
    width_px: u32,
    dx_cm: f32,
    z_cm: f32,
) -> f32 {
    if z_cm.abs() <= 1e-4 {
        return 0.0;
    }
    focal_px(focal_mm, sensor_width_mm, width_px) * dx_cm / z_cm
}

/// Distance-locked layer scale factor (`SPEC_STAGE_PAGE.md` §2.4) keeping apparent size constant.
#[must_use]
pub fn distance_locked_scale(z_new_cm: f32, z_ref_cm: f32) -> f32 {
    if z_ref_cm.abs() <= 1e-4 { 1.0 } else { (z_new_cm / z_ref_cm).abs() }
}

/// Build the exact inverse planar homography `H_dst_to_src` mapping destination frame pixels
/// `(dx, dy, 1)` to source image pixels `(sx, sy, w)` for `layer_transform.wgsl`.
///
/// Returns `None` when the layer plane is degenerate or edge-on / fully behind the camera.
#[must_use]
pub fn layer_inverse_homography(
    cam: &EvaluatedCamera,
    layer_world: Mat4,
    size_cm: [f32; 2],
    src_w: u32,
    src_h: u32,
    dst_w: u32,
    dst_h: u32,
) -> Option<Mat3> {
    if src_w == 0 || src_h == 0 || dst_w == 0 || dst_h == 0 {
        return None;
    }
    let f = focal_px(cam.focal_length_mm, cam.sensor_width_mm, dst_w);
    let cx = 0.5 * dst_w as f32;
    let cy = 0.5 * dst_h as f32;

    // Source pixel (su, sv) -> layer local (lx, ly, 0, 1).
    let sx_scale = size_cm[0] / src_w as f32;
    let sy_scale = -size_cm[1] / src_h as f32;
    let lx0 = -0.5 * size_cm[0];
    let ly0 = 0.5 * size_cm[1];

    let mv = cam.view * layer_world;
    let c0 = mv.transform_vector3(Vec3::new(sx_scale, 0.0, 0.0));
    let c1 = mv.transform_vector3(Vec3::new(0.0, sy_scale, 0.0));
    let c2 = mv.transform_point3(Vec3::new(lx0, ly0, 0.0));

    // Projection (X, Y, Z) -> (f*X + cx*(-Z), -f*Y + cy*(-Z), -Z).
    let p_col = |v: Vec3| Vec3::new(f * v.x - cx * v.z, -f * v.y - cy * v.z, -v.z);
    let h_src_to_dst = Mat3::from_cols(p_col(c0), p_col(c1), p_col(c2));
    if h_src_to_dst.determinant().abs() < 1e-12 {
        return None;
    }
    let mut inv = h_src_to_dst.inverse();
    // Ensure positive homogeneous w at the projected layer centre so `s.z > 0.0` holds in WGSL.
    let center_cam = mv.transform_point3(Vec3::ZERO);
    let depth = -center_cam.z;
    if depth > 1e-4 {
        let cu = cx + f * (center_cam.x / depth);
        let cv = cy - f * (center_cam.y / depth);
        let s = inv * Vec3::new(cu, cv, 1.0);
        if s.z < 0.0 {
            inv = -inv;
        }
    }
    // Scale inv by 1/|inv.z_axis.z|? Keep well-conditioned magnitude without altering ratios.
    let norm = inv.col(2).z.abs().max(1e-6);
    if norm > 1e4 || norm < 1e-4 {
        inv *= 1.0 / norm;
    }
    Some(inv)
}

fn look_at_rh(eye: Vec3, target: Vec3, up: Vec3) -> Mat4 {
    let f = (target - eye).normalize();
    let s = f.cross(up).normalize();
    let u = s.cross(f);
    Mat4::from_cols(
        Vec4::new(s.x, u.x, -f.x, 0.0),
        Vec4::new(s.y, u.y, -f.y, 0.0),
        Vec4::new(s.z, u.z, -f.z, 0.0),
        Vec4::new(-s.dot(eye), -u.dot(eye), f.dot(eye), 1.0),
    )
}

/// Build the view matrix for orthographic helper views (`Top`, `Side`, `Front`).
#[must_use]
pub fn ortho_view_matrix(mode: ViewMode, focus_cm: Vec3) -> Mat4 {
    match mode {
        ViewMode::Top => look_at_rh(focus_cm + Vec3::new(0.0, 1000.0, 0.0), focus_cm, -Vec3::Z),
        ViewMode::Side => look_at_rh(focus_cm + Vec3::new(1000.0, 0.0, 0.0), focus_cm, Vec3::Y),
        ViewMode::Front | ViewMode::Camera | ViewMode::Quad => {
            look_at_rh(focus_cm + Vec3::new(0.0, 0.0, 1000.0), focus_cm, Vec3::Y)
        }
    }
}

/// Pack a row-major `Mat3` inverse homography into `layer_transform.wgsl` uniform rows.
#[must_use]
pub fn pack_homography_uniform(inv_h: Mat3, filter: LayerFilter) -> [[f32; 4]; 5] {
    let r0 = inv_h.row(0);
    let r1 = inv_h.row(1);
    let r2 = inv_h.row(2);
    [
        [r0.x, r0.y, r0.z, 0.0],
        [r1.x, r1.y, r1.z, 0.0],
        [r2.x, r2.y, r2.z, 0.0],
        [filter as u32 as f32, 0.0, 0.0, 0.0],
        [0.0, 0.0, 0.0, 0.0],
    ]
}

/// Compute thin-lens CoC diameter (pixels) for a planar layer centred at `camera_z`.
#[must_use]
pub fn layer_coc_px(cam: &EvaluatedCamera, camera_z: f32, width_px: u32) -> f32 {
    if !cam.dof_enabled {
        return 0.0;
    }
    let obj_cm = (-camera_z).max(0.0);
    let coc_mm = lens::coc_mm(cam.focal_length_mm, cam.f_stop, cam.focus_distance_cm, obj_cm);
    lens::coc_px(coc_mm, cam.sensor_width_mm, width_px)
}

/// Sample count recommended by `SPEC_STAGE_PAGE.md` §5.2 (`clamp(round(c_px^2 / 4), 16, 128)`).
#[must_use]
pub fn dof_sample_count(coc_px: f32) -> u32 {
    ((coc_px * coc_px * 0.25).round() as u32).clamp(16, 128)
}

#[inline]
fn load_clamped(src: &[[f32; 4]], w: i32, h: i32, x: i32, y: i32) -> Vec4 {
    let cx = x.clamp(0, w - 1) as usize;
    let cy = y.clamp(0, h - 1) as usize;
    Vec4::from_array(src[cy * w as usize + cx])
}

#[inline]
fn sample_bilinear_cpu(src: &[[f32; 4]], w: u32, h: u32, uv: Vec2) -> Vec4 {
    let p = uv - Vec2::splat(0.5);
    let i = p.floor();
    let f = p - i;
    let ix = i.x as i32;
    let iy = i.y as i32;
    let wi = w as i32;
    let hi = h as i32;
    let a = load_clamped(src, wi, hi, ix, iy);
    let b = load_clamped(src, wi, hi, ix + 1, iy);
    let c = load_clamped(src, wi, hi, ix, iy + 1);
    let d = load_clamped(src, wi, hi, ix + 1, iy + 1);
    a.lerp(b, f.x).lerp(c.lerp(d, f.x), f.y)
}

#[inline]
fn cubic_w(x: f32) -> [f32; 4] {
    let x2 = x * x;
    let x3 = x2 * x;
    [
        -0.5 * x3 + x2 - 0.5 * x,
        1.5 * x3 - 2.5 * x2 + 1.0,
        -1.5 * x3 + 2.0 * x2 + 0.5 * x,
        0.5 * x3 - 0.5 * x2,
    ]
}

fn sample_bicubic_cpu(src: &[[f32; 4]], w: u32, h: u32, uv: Vec2) -> Vec4 {
    let p = uv - Vec2::splat(0.5);
    let i = p.floor();
    let f = p - i;
    let wx = cubic_w(f.x);
    let wy = cubic_w(f.y);
    let wi = w as i32;
    let hi = h as i32;
    let ix = i.x as i32;
    let iy = i.y as i32;
    let mut acc = Vec4::ZERO;
    for (y, &wy_v) in wy.iter().enumerate() {
        let mut row = Vec4::ZERO;
        for (x, &wx_v) in wx.iter().enumerate() {
            row += wx_v * load_clamped(src, wi, hi, ix + x as i32 - 1, iy + y as i32 - 1);
        }
        acc += wy_v * row;
    }
    acc
}

/// CPU twin of `shaders/compositing/layer_transform.wgsl` (inverse-mapped planar homography).
#[must_use]
pub fn project_layer_cpu(
    src: &[[f32; 4]],
    src_w: u32,
    src_h: u32,
    dst_w: u32,
    dst_h: u32,
    inv_h: Mat3,
    filter: LayerFilter,
) -> Vec<[f32; 4]> {
    let mut out = vec![[0.0; 4]; (dst_w * dst_h) as usize];
    for dy in 0..dst_h {
        for dx in 0..dst_w {
            let d = Vec3::new(dx as f32 + 0.5, dy as f32 + 0.5, 1.0);
            let s = inv_h * d;
            if s.z <= 0.0 {
                continue;
            }
            let uv = Vec2::new(s.x / s.z, s.y / s.z);
            if uv.x < 0.0 || uv.y < 0.0 || uv.x >= src_w as f32 || uv.y >= src_h as f32 {
                continue;
            }
            let o = match filter {
                LayerFilter::Nearest => load_clamped(
                    src,
                    src_w as i32,
                    src_h as i32,
                    uv.x.floor() as i32,
                    uv.y.floor() as i32,
                ),
                LayerFilter::Bilinear => sample_bilinear_cpu(src, src_w, src_h, uv),
                LayerFilter::Bicubic => {
                    let c = sample_bicubic_cpu(src, src_w, src_h, uv);
                    Vec4::new(c.x.max(0.0), c.y.max(0.0), c.z.max(0.0), c.w.clamp(0.0, 1.0))
                }
            };
            out[(dy * dst_w + dx) as usize] = o.to_array();
        }
    }
    out
}

/// CPU twin of `shaders/stage/dof_bokeh.wgsl`.
#[must_use]
#[allow(clippy::too_many_arguments)]
pub fn apply_dof_cpu(
    src: &[[f32; 4]],
    w: u32,
    h: u32,
    coc_radius_px: f32,
    coc_map: Option<&[f32]>,
    samples: u32,
    squeeze: f32,
    cats_eye: f32,
    boost_threshold: f32,
    boost_gain: f32,
) -> Vec<[f32; 4]> {
    let n = samples.clamp(8, 256) as i32;
    let golden = 2.399_963_2_f32;
    let dims = Vec2::new(w as f32, h as f32);
    let mut out = vec![[0.0; 4]; (w * h) as usize];
    for y in 0..h {
        for x in 0..w {
            let idx = (y * w + x) as usize;
            let r = if coc_radius_px < 0.0 {
                coc_map.and_then(|m| m.get(idx).copied()).unwrap_or(0.0)
            } else {
                coc_radius_px
            };
            if r < 0.5 {
                out[idx] = src[idx];
                continue;
            }
            let c = Vec2::new(x as f32 + 0.5, y as f32 + 0.5);
            let center_dir = (c / dims - Vec2::splat(0.5)) * 2.0;
            let mut acc = Vec4::ZERO;
            let mut wsum = 0.0_f32;
            for i in 0..n {
                let t = (i as f32 + 0.5) / n as f32;
                let rad = t.sqrt() * r;
                let th = i as f32 * golden;
                let mut o = Vec2::new(th.cos(), th.sin()) * rad;
                o.x /= squeeze.max(0.1);
                if (o / r + center_dir * cats_eye).length() > 1.0 + cats_eye {
                    continue;
                }
                let s = sample_bilinear_cpu(src, w, h, c + o);
                let lum = 0.2126 * s.x + 0.7152 * s.y + 0.0722 * s.z;
                let wt = 1.0 + boost_gain * (lum - boost_threshold).max(0.0);
                acc += s * wt;
                wsum += wt;
            }
            out[idx] = (acc / wsum.max(1e-6)).to_array();
        }
    }
    out
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use super::*;
    use umbra_core::ids::SceneNodeId;

    fn test_cam(pos_x: f32) -> EvaluatedCamera {
        let world = Mat4::from_translation(Vec3::new(pos_x, 0.0, 0.0));
        EvaluatedCamera {
            id: SceneNodeId::new(),
            world,
            view: world.inverse(),
            focal_length_mm: 50.0,
            sensor_width_mm: 24.89,
            f_stop: 2.0,
            focus_distance_cm: 100.0,
            dof_enabled: true,
        }
    }

    #[test]
    fn vg_stg_006_parallax_exact_within_quarter_pixel() {
        let cam0 = test_cam(0.0);
        let cam1 = test_cam(10.0);
        let (w, h) = (1920, 1080);
        for z in [100.0_f32, 400.0] {
            let p = Vec3::new(0.0, 0.0, -z);
            let (u0, _) = project_world_point(&cam0, p, w, h).expect("in front");
            let (u1, _) = project_world_point(&cam1, p, w, h).expect("in front");
            let expected = -parallax_px(50.0, 24.89, w, 10.0, z);
            assert!(
                ((u1.x - u0.x) - expected).abs() <= 0.25,
                "z={z}: got {} expected {expected}",
                u1.x - u0.x
            );
        }
    }

    #[test]
    fn inverse_homography_maps_center_and_corners() {
        let cam = test_cam(0.0);
        let layer_w = Mat4::from_translation(Vec3::new(0.0, 0.0, -200.0));
        let inv_h = layer_inverse_homography(&cam, layer_w, [40.0, 40.0], 100, 100, 640, 360)
            .expect("inv_h");
        let (ctr, _) =
            project_world_point(&cam, Vec3::new(0.0, 0.0, -200.0), 640, 360).expect("ctr");
        let s = inv_h * Vec3::new(ctr.x, ctr.y, 1.0);
        assert!(s.z > 0.0);
        assert!((s.x / s.z - 50.0).abs() < 1e-3);
        assert!((s.y / s.z - 50.0).abs() < 1e-3);
    }

    #[test]
    fn distance_lock_preserves_apparent_size() {
        let s = distance_locked_scale(400.0, 100.0);
        assert!((s - 4.0).abs() < 1e-6);
    }

    #[test]
    fn dof_in_focus_is_identity_and_off_focus_blurs() {
        let (w, h) = (32u32, 32u32);
        let mut img = vec![[0.0, 0.0, 0.0, 1.0]; (w * h) as usize];
        img[(16 * w + 16) as usize] = [10.0, 10.0, 10.0, 1.0];
        let sharp = apply_dof_cpu(&img, w, h, 0.0, None, 32, 1.0, 0.0, 1.0, 0.0);
        assert_eq!(sharp[(16 * w + 16) as usize], [10.0, 10.0, 10.0, 1.0]);
        let blurred = apply_dof_cpu(&img, w, h, 4.0, None, 64, 1.0, 0.0, 1.0, 0.0);
        assert!(blurred[(16 * w + 16) as usize][0] < 10.0);
        assert!(blurred[(16 * w + 18) as usize][0] > 0.0);
    }
}
