//! Flattened 3D layer rasterizer and material model (`SPEC_STAGE_PAGE.md` §9; M7-05, M7-06, M7-07).
//!
//! Provides the exact CPU reference matching `shaders/stage/flat3d_toon.wgsl` and
//! `shaders/stage/outline.wgsl`: linear blend skinning (max 256 joints), orthographic or
//! perspective flattening into an `RGBA32F` colour buffer + view-normal/linear-depth G-buffer,
//! depth-sorted into the Stage multiplane.

use glam::{Mat4, Vec2, Vec3, Vec4};
use umbra_core::scene::Flat3dStyle;

use crate::camera::perspective_matrix;
use crate::eval::EvaluatedCamera;

/// Maximum joints per skinned mesh (`SPEC_STAGE_PAGE.md` §9.1).
pub const MAX_SKIN_JOINTS: usize = 256;

/// One vertex of a 3D mesh matching `VsIn` in `shaders/stage/flat3d_toon.wgsl`.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Vertex3d {
    pub position: [f32; 3],
    pub normal: [f32; 3],
    pub uv: [f32; 2],
    pub joints: [u32; 4],
    pub weights: [f32; 4],
}

/// CPU-side indexed 3D mesh.
#[derive(Debug, Clone, PartialEq)]
pub struct Mesh3d {
    pub name: String,
    pub vertices: Vec<Vertex3d>,
    pub indices: Vec<u32>,
}

/// Flattened 3D camera matrices matching `Camera` in `shaders/stage/flat3d_toon.wgsl`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Flat3dCamera {
    pub view: Mat4,
    pub view_proj: Mat4,
}

impl Flat3dCamera {
    /// Perspective 3D camera linked directly to the Stage camera (`SPEC_STAGE_PAGE.md` §9.3; M7-07).
    #[must_use]
    pub fn from_stage_camera(cam: &EvaluatedCamera, width_px: u32, height_px: u32) -> Self {
        let proj = perspective_matrix(cam, width_px, height_px);
        Self { view: cam.view, view_proj: proj * cam.view }
    }

    /// Orthographic flattening camera (right-handed, looking down `-Z`).
    #[must_use]
    pub fn orthographic(width_cm: f32, height_cm: f32, near: f32, far: f32, view: Mat4) -> Self {
        let hw = (0.5 * width_cm).max(1e-3);
        let hh = (0.5 * height_cm).max(1e-3);
        let nf = 1.0 / (near - far);
        let proj = Mat4::from_cols(
            Vec4::new(1.0 / hw, 0.0, 0.0, 0.0),
            Vec4::new(0.0, 1.0 / hh, 0.0, 0.0),
            Vec4::new(0.0, 0.0, nf, 0.0),
            Vec4::new(0.0, 0.0, near * nf, 1.0),
        );
        Self { view, view_proj: proj * view }
    }
}

/// Material parameters matching `Material` in `shaders/stage/flat3d_toon.wgsl` (`SPEC_STAGE §9.2`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Flat3dMaterial {
    pub base_rgba: [f32; 4],
    pub style: Flat3dStyle,
    pub toon_bands: u8,
    pub band_softness: f32,
    pub rim_strength: f32,
    pub light_dir_view: [f32; 3],
    pub ambient: f32,
    pub shade_color: [f32; 3],
}

impl Default for Flat3dMaterial {
    fn default() -> Self {
        Self {
            base_rgba: [0.85, 0.56, 0.30, 1.0],
            style: Flat3dStyle::Toon,
            toon_bands: 3,
            band_softness: 0.05,
            rim_strength: 0.18,
            light_dir_view: [0.45, 0.65, 0.61],
            ambient: 0.08,
            shade_color: [0.28, 0.24, 0.38],
        }
    }
}

impl Flat3dMaterial {
    /// Pack into the 4x `vec4f` layout of `Material` in `shaders/stage/flat3d_toon.wgsl`.
    #[must_use]
    pub fn pack_uniform(&self) -> [[f32; 4]; 4] {
        let style_f = match self.style {
            Flat3dStyle::Toon => 0.0,
            Flat3dStyle::Flat => 1.0,
            Flat3dStyle::Silhouette => 2.0,
        };
        [
            self.base_rgba,
            [style_f, f32::from(self.toon_bands.max(1)), self.band_softness, self.rim_strength],
            [self.light_dir_view[0], self.light_dir_view[1], self.light_dir_view[2], self.ambient],
            [self.shade_color[0], self.shade_color[1], self.shade_color[2], 1.0],
        ]
    }
}

/// Build an inverted-hull outline extrusion mesh (`SPEC_STAGE_PAGE.md` §9.2; M7-06):
/// extrudes every vertex along its unit normal by `thickness_cm` and flips triangle winding
/// so back-face culling draws only the outer silhouette shell.
#[must_use]
pub fn inverted_hull_mesh(mesh: &Mesh3d, thickness_cm: f32) -> Mesh3d {
    let t = thickness_cm.max(0.0);
    let vertices = mesh
        .vertices
        .iter()
        .map(|v| {
            let n = Vec3::from_array(v.normal).normalize_or(Vec3::Z);
            let p = Vec3::from_array(v.position) + n * t;
            Vertex3d { position: p.to_array(), ..*v }
        })
        .collect();
    let mut indices = Vec::with_capacity(mesh.indices.len());
    for &tri in mesh.indices.as_chunks::<3>().0 {
        indices.extend_from_slice(&[tri[0], tri[2], tri[1]]);
    }
    Mesh3d { name: format!("{}_hull", mesh.name), vertices, indices }
}

/// Evaluate MToon-style emissive + shade-shift tinted ramp (`SPEC_STAGE_PAGE.md` §9.2; M7-06).
#[must_use]
pub fn shade_mtoon_fragment(
    n_view: Vec3,
    mat: &Flat3dMaterial,
    shade_shift: f32,
    emissive_rgb: [f32; 3],
) -> [f32; 4] {
    let n = n_view.normalize_or(Vec3::Z);
    let base = [mat.base_rgba[0], mat.base_rgba[1], mat.base_rgba[2]];
    let a = mat.base_rgba[3];
    let ldir = Vec3::from_array(mat.light_dir_view).normalize_or(Vec3::Z);
    let ndl = (n.dot(ldir) * 0.5 + 0.5 + shade_shift).clamp(0.0, 1.0);
    let bands = f32::from(mat.toon_bands.max(1));
    let soft = mat.band_softness.max(1e-3);
    let q = (ndl * bands).floor() / bands;
    let fr = (ndl * bands).fract();
    let ramp = q + smoothstep(1.0 - soft, 1.0, fr) / bands;
    let rim = (1.0 - n.z.max(0.0)).powf(4.0) * mat.rim_strength;
    let c = [0, 1, 2].map(|i| {
        let lit = mat.shade_color[i] + (1.0 - mat.shade_color[i]) * ramp;
        base[i] * (lit + mat.ambient) + rim + emissive_rgb[i]
    });
    [c[0] * a, c[1] * a, c[2] * a, a]
}

/// Output buffers of a flattened 3D render pass (colour + view-normal/linear-depth G-buffer).
#[derive(Debug, Clone)]
pub struct Flat3dBuffer {
    pub width: u32,
    pub height: u32,
    pub color: Vec<[f32; 4]>,
    pub gbuf: Vec<[f32; 4]>,
}

/// Evaluate linear blend skinning matrix for one vertex (max 4 influences).
#[must_use]
pub fn skin_matrix(v: &Vertex3d, joints: &[Mat4]) -> Mat4 {
    let wsum = v.weights[0] + v.weights[1] + v.weights[2] + v.weights[3];
    if wsum <= 0.0 || joints.is_empty() {
        return Mat4::IDENTITY;
    }
    let mut m = Mat4::ZERO;
    for k in 0..4 {
        let w = v.weights[k];
        if w > 0.0 {
            let ji = (v.joints[k] as usize).min(joints.len() - 1);
            m += joints[ji] * w;
        }
    }
    m
}

/// Build a unit cube mesh centred at origin with outward face normals (`size_cm` per side).
#[must_use]
pub fn cube_mesh(size_cm: f32) -> Mesh3d {
    let h = 0.5 * size_cm;
    let faces: [([f32; 3], [[f32; 3]; 4]); 6] = [
        ([0.0, 0.0, 1.0], [[-h, -h, h], [h, -h, h], [h, h, h], [-h, h, h]]),
        ([0.0, 0.0, -1.0], [[h, -h, -h], [-h, -h, -h], [-h, h, -h], [h, h, -h]]),
        ([1.0, 0.0, 0.0], [[h, -h, h], [h, -h, -h], [h, h, -h], [h, h, h]]),
        ([-1.0, 0.0, 0.0], [[-h, -h, -h], [-h, -h, h], [-h, h, h], [-h, h, -h]]),
        ([0.0, 1.0, 0.0], [[-h, h, h], [h, h, h], [h, h, -h], [-h, h, -h]]),
        ([0.0, -1.0, 0.0], [[-h, -h, -h], [h, -h, -h], [h, -h, h], [-h, -h, h]]),
    ];
    let uvs = [[0.0, 1.0], [1.0, 1.0], [1.0, 0.0], [0.0, 0.0]];
    let mut vertices = Vec::with_capacity(24);
    let mut indices = Vec::with_capacity(36);
    for (n, corners) in faces {
        let base = vertices.len() as u32;
        for (p, uv) in corners.into_iter().zip(uvs) {
            vertices.push(Vertex3d {
                position: p,
                normal: n,
                uv,
                joints: [0; 4],
                weights: [0.0; 4],
            });
        }
        indices.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
    }
    Mesh3d { name: "cube".into(), vertices, indices }
}

/// Build a UV sphere mesh centred at origin (`radius_cm`, `segs` longitude, `rings` latitude).
#[must_use]
pub fn uv_sphere_mesh(radius_cm: f32, segs: u32, rings: u32) -> Mesh3d {
    let segs = segs.max(6);
    let rings = rings.max(4);
    let mut vertices = Vec::new();
    let mut indices = Vec::new();
    for r in 0..=rings {
        let v = r as f32 / rings as f32;
        let phi = v * std::f32::consts::PI;
        let (sp, cp) = phi.sin_cos();
        for s in 0..=segs {
            let u = s as f32 / segs as f32;
            let theta = u * std::f32::consts::TAU;
            let (st, ct) = theta.sin_cos();
            let n = [sp * ct, cp, sp * st];
            vertices.push(Vertex3d {
                position: [n[0] * radius_cm, n[1] * radius_cm, n[2] * radius_cm],
                normal: n,
                uv: [u, v],
                joints: [0; 4],
                weights: [0.0; 4],
            });
        }
    }
    let stride = segs + 1;
    for r in 0..rings {
        for s in 0..segs {
            let a = r * stride + s;
            let b = a + 1;
            let c = (r + 1) * stride + s;
            let d = c + 1;
            indices.extend_from_slice(&[a, c, b, b, c, d]);
        }
    }
    Mesh3d { name: "sphere".into(), vertices, indices }
}

/// Match `smoothstep(edge0, edge1, x)` in WGSL.
#[inline]
fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0).max(1e-6)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Fragment shading matching `fs_main` in `shaders/stage/flat3d_toon.wgsl` 1:1.
#[must_use]
pub fn shade_flat3d_fragment(n_view: Vec3, mat: &Flat3dMaterial) -> [f32; 4] {
    let n = if n_view.length_squared() > 1e-12 { n_view.normalize() } else { Vec3::Z };
    let base = [mat.base_rgba[0], mat.base_rgba[1], mat.base_rgba[2]];
    let a = mat.base_rgba[3];
    let c = match mat.style {
        Flat3dStyle::Silhouette | Flat3dStyle::Flat => base,
        Flat3dStyle::Toon => {
            let ldir = Vec3::from_array(mat.light_dir_view).normalize_or(Vec3::Z);
            let ndl = n.dot(ldir) * 0.5 + 0.5;
            let bands = f32::from(mat.toon_bands.max(1));
            let soft = mat.band_softness.max(1e-3);
            let q = (ndl * bands).floor() / bands;
            let fr = (ndl * bands).fract();
            let ramp = q + smoothstep(1.0 - soft, 1.0, fr) / bands;
            let rim = (1.0 - n.z.max(0.0)).powf(4.0) * mat.rim_strength;
            [0, 1, 2].map(|i| {
                let lit = mat.shade_color[i] + (1.0 - mat.shade_color[i]) * ramp;
                base[i] * (lit + mat.ambient) + rim
            })
        }
    };
    [c[0] * a, c[1] * a, c[2] * a, a]
}

fn edge_fn(a: Vec2, b: Vec2, c: Vec2) -> f32 {
    (b.x - a.x) * (c.y - a.y) - (b.y - a.y) * (c.x - a.x)
}

/// CPU software rasterizer matching `shaders/stage/flat3d_toon.wgsl` (`SPEC_STAGE_PAGE.md` §9).
#[must_use]
pub fn rasterize_flat3d_cpu(
    mesh: &Mesh3d,
    joints: &[Mat4],
    model: Mat4,
    cam: &Flat3dCamera,
    mat: &Flat3dMaterial,
    width: u32,
    height: u32,
) -> Flat3dBuffer {
    let w = width.max(1);
    let h = height.max(1);
    let count = (w * h) as usize;
    let mut color = vec![[0.0_f32; 4]; count];
    let mut gbuf = vec![[0.0_f32, 0.0, 0.0, 1e6]; count];
    let mut zbuf = vec![f32::INFINITY; count];

    let xform = |v: &Vertex3d| -> (Vec4, Vec3, f32) {
        let skin = skin_matrix(v, joints);
        let world =
            model * skin * Vec4::from_array([v.position[0], v.position[1], v.position[2], 1.0]);
        let view_p = cam.view * world;
        let clip = cam.view_proj * world;
        let n_view = (cam.view
            * model
            * skin
            * Vec4::from_array([v.normal[0], v.normal[1], v.normal[2], 0.0]))
        .truncate();
        (clip, n_view, -view_p.z)
    };

    let to_screen = |clip: Vec4| -> Option<(Vec2, f32)> {
        if clip.w <= 1e-4 {
            return None;
        }
        let inv_w = 1.0 / clip.w;
        let ndc_x = clip.x * inv_w;
        let ndc_y = clip.y * inv_w;
        let sx = (ndc_x * 0.5 + 0.5) * w as f32;
        let sy = (0.5 - ndc_y * 0.5) * h as f32;
        Some((Vec2::new(sx, sy), inv_w))
    };

    for &tri in mesh.indices.as_chunks::<3>().0 {
        let (v0, v1, v2) = (
            &mesh.vertices[tri[0] as usize],
            &mesh.vertices[tri[1] as usize],
            &mesh.vertices[tri[2] as usize],
        );
        let (c0, n0, d0) = xform(v0);
        let (c1, n1, d1) = xform(v1);
        let (c2, n2, d2) = xform(v2);
        let (Some((p0, w0)), Some((p1, w1)), Some((p2, w2))) =
            (to_screen(c0), to_screen(c1), to_screen(c2))
        else {
            continue;
        };
        let area = edge_fn(p0, p1, p2);
        if area.abs() < 1e-5 {
            continue;
        }
        let inv_area = 1.0 / area;
        let min_x = p0.x.min(p1.x).min(p2.x).floor().max(0.0) as u32;
        let max_x = p0.x.max(p1.x).max(p2.x).ceil().min((w - 1) as f32) as u32;
        let min_y = p0.y.min(p1.y).min(p2.y).floor().max(0.0) as u32;
        let max_y = p0.y.max(p1.y).max(p2.y).ceil().min((h - 1) as f32) as u32;

        for y in min_y..=max_y {
            for x in min_x..=max_x {
                let p = Vec2::new(x as f32 + 0.5, y as f32 + 0.5);
                let b0 = edge_fn(p1, p2, p) * inv_area;
                let b1 = edge_fn(p2, p0, p) * inv_area;
                let b2 = 1.0 - b0 - b1;
                if b0 < 0.0 || b1 < 0.0 || b2 < 0.0 {
                    continue;
                }
                let interp_w = b0 * w0 + b1 * w1 + b2 * w2;
                if interp_w <= 1e-8 {
                    continue;
                }
                let pc0 = b0 * w0 / interp_w;
                let pc1 = b1 * w1 / interp_w;
                let pc2 = b2 * w2 / interp_w;
                let depth = pc0 * d0 + pc1 * d1 + pc2 * d2;
                let idx = (y * w + x) as usize;
                if depth <= 0.0 || depth >= zbuf[idx] {
                    continue;
                }
                zbuf[idx] = depth;
                let n = (n0 * pc0 + n1 * pc1 + n2 * pc2).normalize_or(Vec3::Z);
                color[idx] = shade_flat3d_fragment(n, mat);
                gbuf[idx] = [n.x, n.y, n.z, depth];
            }
        }
    }

    Flat3dBuffer { width: w, height: h, color, gbuf }
}

/// CPU reference matching `shaders/stage/outline.wgsl` (`SPEC_STAGE_PAGE.md` §9.3).
#[must_use]
pub fn apply_outline_cpu(
    buf: &Flat3dBuffer,
    width_px: f32,
    depth_thresh: f32,
    normal_thresh: f32,
    opacity: f32,
    outline_rgb: [f32; 3],
) -> Vec<[f32; 4]> {
    let w = buf.width as i32;
    let h = buf.height as i32;
    let step_w = (width_px.round() as i32).max(1);
    let sample_g = |x: i32, y: i32| -> [f32; 4] {
        let cx = x.clamp(0, w - 1);
        let cy = y.clamp(0, h - 1);
        buf.gbuf[(cy * w + cx) as usize]
    };
    let mut out = vec![[0.0_f32; 4]; buf.color.len()];
    for y in 0..h {
        for x in 0..w {
            let c = sample_g(x, y);
            let mut edge = 0.0_f32;
            for oy in -1..=1 {
                for ox in -1..=1 {
                    if ox == 0 && oy == 0 {
                        continue;
                    }
                    let s = sample_g(x + ox * step_w, y + oy * step_w);
                    let dd = (s[3] - c[3]).abs() / c[3].max(1e-3);
                    let nd = 1.0 - (s[0] * c[0] + s[1] * c[1] + s[2] * c[2]);
                    if dd >= depth_thresh || nd >= normal_thresh {
                        edge = 1.0;
                    }
                }
            }
            let idx = (y * w + x) as usize;
            let px = buf.color[idx];
            let a = edge * opacity;
            let oa = px[3].max(a);
            out[idx] = [
                px[0] + (outline_rgb[0] * oa - px[0]) * a,
                px[1] + (outline_rgb[1] * oa - px[1]) * a,
                px[2] + (outline_rgb[2] * oa - px[2]) * a,
                oa,
            ];
        }
    }
    out
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use super::*;

    fn test_cam() -> EvaluatedCamera {
        EvaluatedCamera {
            id: umbra_core::ids::SceneNodeId::new(),
            world: Mat4::from_translation(Vec3::new(0.0, 0.0, 200.0)),
            view: Mat4::from_translation(Vec3::new(0.0, 0.0, -200.0)),
            focal_length_mm: 35.0,
            sensor_width_mm: 24.89,
            f_stop: 4.0,
            focus_distance_cm: 200.0,
            dof_enabled: false,
        }
    }

    #[test]
    fn cube_rasterizes_toon_flat_and_silhouette() {
        let mesh = cube_mesh(60.0);
        let cam = Flat3dCamera::from_stage_camera(&test_cam(), 128, 96);
        let model = Mat4::from_rotation_y(0.55) * Mat4::from_rotation_x(0.35);

        for style in [Flat3dStyle::Toon, Flat3dStyle::Flat, Flat3dStyle::Silhouette] {
            let mat = Flat3dMaterial { style, ..Flat3dMaterial::default() };
            let buf = rasterize_flat3d_cpu(&mesh, &[], model, &cam, &mat, 128, 96);
            let covered = buf.color.iter().filter(|p| p[3] > 0.5).count();
            assert!(covered > 200, "style {style:?} should cover central pixels, got {covered}");
        }
    }

    #[test]
    fn ortho_flattening_and_outline_produce_edges() {
        let mesh = cube_mesh(40.0);
        let cam = Flat3dCamera::orthographic(
            120.0,
            90.0,
            1.0,
            1000.0,
            Mat4::from_translation(Vec3::new(0.0, 0.0, -200.0)),
        );
        let model = Mat4::from_rotation_y(0.5) * Mat4::from_rotation_x(0.4);
        let mat = Flat3dMaterial::default();
        let buf = rasterize_flat3d_cpu(&mesh, &[], model, &cam, &mat, 96, 72);
        let outlined = apply_outline_cpu(&buf, 1.5, 0.05, 0.25, 1.0, [0.0, 0.0, 0.0]);
        let diff_px = buf
            .color
            .iter()
            .zip(outlined.iter())
            .filter(|(a, b)| (a[0] - b[0]).abs() > 0.05 || (a[3] - b[3]).abs() > 0.05)
            .count();
        assert!(diff_px > 40, "outline pass should mark silhouette/crease edges, got {diff_px}");
    }

    #[test]
    fn linked_3d_camera_matches_2d_layer_parallax_within_0_25_px() {
        // M7-07 parity check: camera shifts +12 cm along X; compare projected centre of a 3D mesh
        // at Z=0 with a 2D Stage layer at Z=0.
        let z_world = 0.0_f32;
        let cam0 = test_cam();
        let mut cam1 = test_cam();
        cam1.world = Mat4::from_translation(Vec3::new(12.0, 0.0, 200.0));
        cam1.view = Mat4::from_translation(Vec3::new(-12.0, 0.0, -200.0));

        let (p2d_0, _) =
            crate::camera::project_world_point(&cam0, Vec3::new(0.0, 0.0, z_world), 1920, 1080)
                .expect("cam0 point must project");
        let (p2d_1, _) =
            crate::camera::project_world_point(&cam1, Vec3::new(0.0, 0.0, z_world), 1920, 1080)
                .expect("cam1 point must project");
        let dx_2d = p2d_1.x - p2d_0.x;

        let f0 = Flat3dCamera::from_stage_camera(&cam0, 1920, 1080);
        let f1 = Flat3dCamera::from_stage_camera(&cam1, 1920, 1080);
        let proj_u = |fc: &Flat3dCamera| {
            let clip = fc.view_proj * Vec4::new(0.0, 0.0, z_world, 1.0);
            ((clip.x / clip.w) * 0.5 + 0.5) * 1920.0
        };
        let dx_3d = proj_u(&f1) - proj_u(&f0);
        assert!(
            (dx_3d - dx_2d).abs() <= 0.25,
            "3D camera parallax {dx_3d} must match 2D layer parallax {dx_2d} within 0.25 px"
        );
    }
}
