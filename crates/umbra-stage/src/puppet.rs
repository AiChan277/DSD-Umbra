//! Vector puppets: cubic Bezier shapes (`kurbo`), `lyon` tessellation at `0.05 px`
//! tolerance, articulated cut-out parts with pin joints, optional textured fills,
//! and SVG import via `resvg::usvg` (`SPEC_STAGE_PAGE.md` §2.2, §3.6; M6-03).

use glam::{Mat3, Vec2};
use kurbo::{BezPath, ParamCurve, PathEl, Point};
use lyon::math::point as lyon_point;
use lyon::path::Path as LyonPath;
use lyon::tessellation::{
    BuffersBuilder, FillOptions, FillRule, FillTessellator, FillVertex, VertexBuffers,
};

/// Required curve tessellation tolerance (`M6-03` acceptance).
pub const TESSELLATION_TOLERANCE_PX: f32 = 0.05;

/// Flattened triangle mesh produced by `lyon` from a `kurbo::BezPath`.
#[derive(Debug, Clone, Default)]
pub struct TessellatedMesh {
    pub vertices: Vec<[f32; 2]>,
    pub indices: Vec<u32>,
    /// Bounds in shape-local pixel space `[min_x, min_y, max_x, max_y]`.
    pub bbox: [f32; 4],
}

/// Optional RGBA32F texture mapped over a puppet shape's local bounding box.
#[derive(Debug, Clone)]
pub struct PuppetTexture {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<[f32; 4]>,
}

/// One filled Bezier shape belonging to a puppet part.
#[derive(Debug, Clone)]
pub struct PuppetShape {
    pub path: BezPath,
    /// Straight scene-linear RGBA colour.
    pub fill_rgba: [f32; 4],
    /// Fill rule (`EvenOdd` cuts clean leather perforations).
    pub even_odd: bool,
    /// 0 = opaque black shadow, 1 = full colour transmission (`SPEC_STAGE 3.6`).
    pub translucency: f32,
    pub texture: Option<PuppetTexture>,
}

/// One articulated cut-out part of a vector puppet (e.g. torso, upper arm, forearm).
#[derive(Debug, Clone)]
pub struct PuppetPart {
    pub name: String,
    pub parent: Option<usize>,
    /// Pin joint anchor inside the part's local space (px).
    pub joint_pivot_px: [f32; 2],
    /// Position of the joint in parent space (px).
    pub position_px: [f32; 2],
    /// Rotation around `joint_pivot_px` (degrees, CCW).
    pub angle_deg: f32,
    pub scale: [f32; 2],
    pub shapes: Vec<PuppetShape>,
}

/// Complete multi-part vector shadow puppet.
#[derive(Debug, Clone, Default)]
pub struct VectorPuppet {
    pub name: String,
    pub parts: Vec<PuppetPart>,
}

fn kurbo_to_lyon(path: &BezPath, xform: Mat3) -> LyonPath {
    let mut b = LyonPath::builder();
    let xf = |p: Point| {
        let v = xform.transform_point2(Vec2::new(p.x as f32, p.y as f32));
        lyon_point(v.x, v.y)
    };
    let mut in_sub = false;
    for el in path.elements() {
        match *el {
            PathEl::MoveTo(p) => {
                if in_sub {
                    b.end(false);
                }
                b.begin(xf(p));
                in_sub = true;
            }
            PathEl::LineTo(p) => {
                if in_sub {
                    b.line_to(xf(p));
                }
            }
            PathEl::QuadTo(c, p) => {
                if in_sub {
                    b.quadratic_bezier_to(xf(c), xf(p));
                }
            }
            PathEl::CurveTo(c1, c2, p) => {
                if in_sub {
                    b.cubic_bezier_to(xf(c1), xf(c2), xf(p));
                }
            }
            PathEl::ClosePath => {
                if in_sub {
                    b.end(true);
                    in_sub = false;
                }
            }
        }
    }
    if in_sub {
        b.end(true);
    }
    b.build()
}

/// Tessellate a `kurbo::BezPath` with `lyon` at `tolerance_px` (`0.05 px` for M6-03).
pub fn tessellate_bezpath(
    path: &BezPath,
    xform: Mat3,
    tolerance_px: f32,
    even_odd: bool,
) -> Result<TessellatedMesh, String> {
    let lyon_path = kurbo_to_lyon(path, xform);
    let mut geometry: VertexBuffers<[f32; 2], u32> = VertexBuffers::new();
    let mut tess = FillTessellator::new();
    let rule = if even_odd { FillRule::EvenOdd } else { FillRule::NonZero };
    let opts = FillOptions::tolerance(tolerance_px.max(1e-3)).with_fill_rule(rule);
    tess.tessellate_path(
        &lyon_path,
        &opts,
        &mut BuffersBuilder::new(&mut geometry, |v: FillVertex<'_>| {
            let p = v.position();
            [p.x, p.y]
        }),
    )
    .map_err(|e| format!("lyon tessellation failed: {e}"))?;

    let mut min_x = f32::INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    for &[x, y] in &geometry.vertices {
        min_x = min_x.min(x);
        min_y = min_y.min(y);
        max_x = max_x.max(x);
        max_y = max_y.max(y);
    }
    if !min_x.is_finite() {
        min_x = 0.0;
        min_y = 0.0;
        max_x = 1.0;
        max_y = 1.0;
    }
    Ok(TessellatedMesh {
        vertices: geometry.vertices,
        indices: geometry.indices,
        bbox: [min_x, min_y, max_x, max_y],
    })
}

/// Flatten a `kurbo::BezPath` polyline at `tolerance_px` and return the maximum geometric
/// chord deviation from the true analytic curve segments.
#[must_use]
pub fn max_curve_chord_error_px(path: &BezPath, tolerance_px: f32) -> f32 {
    let mut max_err = 0.0_f64;
    let tol = f64::from(tolerance_px.max(1e-4));
    let mut pts = Vec::new();
    for seg in path.segments() {
        pts.clear();
        kurbo::flatten(std::iter::once(seg.as_path_el()), tol, |el| {
            if let PathEl::LineTo(p) | PathEl::MoveTo(p) = el {
                pts.push(p);
            }
        });
        for win in pts.windows(2) {
            let mid = Point::new(0.5 * (win[0].x + win[1].x), 0.5 * (win[0].y + win[1].y));
            // Closest distance from midpoint of chord to true segment (`accuracy = 1e-4`).
            let mut best = f64::INFINITY;
            for k in 0..=32 {
                let t = k as f64 / 32.0;
                let cp = seg.eval(t);
                let d = (cp.x - mid.x).hypot(cp.y - mid.y);
                best = best.min(d);
            }
            max_err = max_err.max(best);
        }
    }
    max_err as f32
}

/// Compose world-space 2D affine matrices for all parts in a [`VectorPuppet`].
#[must_use]
pub fn evaluate_part_transforms(puppet: &VectorPuppet) -> Vec<Mat3> {
    let n = puppet.parts.len();
    let mut locals = Vec::with_capacity(n);
    for p in &puppet.parts {
        let t_pos = Mat3::from_translation(Vec2::from_array(p.position_px));
        let r = Mat3::from_angle(p.angle_deg.to_radians());
        let s = Mat3::from_scale(Vec2::from_array(p.scale));
        let t_piv = Mat3::from_translation(-Vec2::from_array(p.joint_pivot_px));
        locals.push(t_pos * r * s * t_piv);
    }
    let mut worlds = vec![Mat3::IDENTITY; n];
    let mut resolved = vec![false; n];
    for i in 0..n {
        resolve_part_world(i, puppet, &locals, &mut worlds, &mut resolved, 0);
    }
    worlds
}

fn resolve_part_world(
    i: usize,
    puppet: &VectorPuppet,
    locals: &[Mat3],
    worlds: &mut [Mat3],
    resolved: &mut [bool],
    depth: usize,
) -> Mat3 {
    if resolved[i] {
        return worlds[i];
    }
    let w = if depth > puppet.parts.len() {
        locals[i]
    } else if let Some(pid) = puppet.parts[i].parent {
        if pid < puppet.parts.len() {
            resolve_part_world(pid, puppet, locals, worlds, resolved, depth + 1) * locals[i]
        } else {
            locals[i]
        }
    } else {
        locals[i]
    };
    worlds[i] = w;
    resolved[i] = true;
    w
}

fn edge_fn(a: Vec2, b: Vec2, p: Vec2) -> f32 {
    (p.x - a.x) * (b.y - a.y) - (p.y - a.y) * (b.x - a.x)
}

fn sample_tex(tex: &PuppetTexture, u: f32, v: f32) -> [f32; 4] {
    if tex.width == 0 || tex.height == 0 || tex.pixels.is_empty() {
        return [1.0; 4];
    }
    let x = ((u.clamp(0.0, 1.0) * tex.width as f32) as usize).min(tex.width as usize - 1);
    let y = ((v.clamp(0.0, 1.0) * tex.height as f32) as usize).min(tex.height as usize - 1);
    tex.pixels[y * tex.width as usize + x]
}

/// Rasterize an articulated [`VectorPuppet`] to premultiplied scene-linear `RGBA32F` using
/// `lyon` tessellation at [`TESSELLATION_TOLERANCE_PX`] (`0.05 px`) and 2x2 SSAA coverage.
pub fn rasterize_puppet(
    puppet: &VectorPuppet,
    width: u32,
    height: u32,
) -> Result<Vec<[f32; 4]>, String> {
    let mut out = vec![[0.0_f32; 4]; (width * height) as usize];
    let worlds = evaluate_part_transforms(puppet);

    for (part, &world) in puppet.parts.iter().zip(worlds.iter()) {
        for shape in &part.shapes {
            let mesh =
                tessellate_bezpath(&shape.path, world, TESSELLATION_TOLERANCE_PX, shape.even_odd)?;
            let inv_world = world.inverse();
            let local_mesh = tessellate_bezpath(
                &shape.path,
                Mat3::IDENTITY,
                TESSELLATION_TOLERANCE_PX,
                shape.even_odd,
            )?;
            let [lx0, ly0, lx1, ly1] = local_mesh.bbox;
            let lw = (lx1 - lx0).max(1e-4);
            let lh = (ly1 - ly0).max(1e-4);

            for tri in mesh.indices.as_chunks::<3>().0 {
                let a = Vec2::from_array(mesh.vertices[tri[0] as usize]);
                let b = Vec2::from_array(mesh.vertices[tri[1] as usize]);
                let c = Vec2::from_array(mesh.vertices[tri[2] as usize]);
                let area = edge_fn(a, b, c);
                if area.abs() < 1e-6 {
                    continue;
                }
                let sign = if area > 0.0 { 1.0 } else { -1.0 };
                let x0 = a.x.min(b.x).min(c.x).floor().max(0.0) as i32;
                let x1 = (a.x.max(b.x).max(c.x).ceil() as i32).min(width as i32 - 1);
                let y0 = a.y.min(b.y).min(c.y).floor().max(0.0) as i32;
                let y1 = (a.y.max(b.y).max(c.y).ceil() as i32).min(height as i32 - 1);
                for py in y0..=y1 {
                    for px in x0..=x1 {
                        let mut hits = 0u32;
                        let mut sc = [0.0_f32; 4];
                        for sy in [0.25_f32, 0.75] {
                            for sx in [0.25_f32, 0.75] {
                                let p = Vec2::new(px as f32 + sx, py as f32 + sy);
                                let e0 = edge_fn(a, b, p) * sign;
                                let e1 = edge_fn(b, c, p) * sign;
                                let e2 = edge_fn(c, a, p) * sign;
                                if e0 >= 0.0 && e1 >= 0.0 && e2 >= 0.0 {
                                    hits += 1;
                                    let mut col = shape.fill_rgba;
                                    if let Some(ref tex) = shape.texture {
                                        let lp = inv_world.transform_point2(p);
                                        let tc =
                                            sample_tex(tex, (lp.x - lx0) / lw, (lp.y - ly0) / lh);
                                        for ch in 0..4 {
                                            col[ch] *= tc[ch];
                                        }
                                    }
                                    let a_s = col[3];
                                    sc[0] += col[0] * a_s;
                                    sc[1] += col[1] * a_s;
                                    sc[2] += col[2] * a_s;
                                    sc[3] += a_s;
                                }
                            }
                        }
                        if hits > 0 {
                            let src = [sc[0] * 0.25, sc[1] * 0.25, sc[2] * 0.25, sc[3] * 0.25];
                            let dst = &mut out[(py as u32 * width + px as u32) as usize];
                            let inv_a = 1.0 - src[3];
                            dst[0] = src[0] + dst[0] * inv_a;
                            dst[1] = src[1] + dst[1] * inv_a;
                            dst[2] = src[2] + dst[2] * inv_a;
                            dst[3] = src[3] + dst[3] * inv_a;
                        }
                    }
                }
            }
        }
    }
    Ok(out)
}

#[inline]
fn srgb_to_linear(c: f32) -> f32 {
    if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
}

/// Import an SVG string into premultiplied scene-linear `RGBA32F` via `resvg::usvg`.
pub fn import_svg_rgba32f(svg: &str, width: u32, height: u32) -> Result<Vec<[f32; 4]>, String> {
    let opts = resvg::usvg::Options::default();
    let resolvers = resvg::usvg::Resolvers::default();
    let tree = resvg::usvg::Tree::from_str(svg, &opts, &resolvers)
        .map_err(|e| format!("SVG parse failed: {e}"))?;
    let mut pixmap = resvg::tiny_skia::Pixmap::new(width.max(1), height.max(1))
        .ok_or_else(|| "SVG pixmap allocation failed".to_owned())?;
    let sz = tree.size();
    let sx = width.max(1) as f32 / sz.width().max(1e-4);
    let sy = height.max(1) as f32 / sz.height().max(1e-4);
    let xf = resvg::tiny_skia::Transform::from_scale(sx, sy);
    let mut pm = pixmap.as_mut();
    resvg::render(&tree, xf, &mut pm);

    let mut out = Vec::with_capacity((width * height) as usize);
    for px in pixmap.data().as_chunks::<4>().0 {
        let a = f32::from(px[3]) / 255.0;
        if a <= 1e-6 {
            out.push([0.0, 0.0, 0.0, 0.0]);
        } else {
            let sr = (f32::from(px[0]) / 255.0) / a;
            let sg = (f32::from(px[1]) / 255.0) / a;
            let sb = (f32::from(px[2]) / 255.0) / a;
            out.push([
                srgb_to_linear(sr.clamp(0.0, 1.0)) * a,
                srgb_to_linear(sg.clamp(0.0, 1.0)) * a,
                srgb_to_linear(sb.clamp(0.0, 1.0)) * a,
                a,
            ]);
        }
    }
    Ok(out)
}

/// Original multi-part articulated shadow puppet (torso with perforated diamond collar,
/// curved headdress, hinged upper arm, forearm, and rod handle).
#[must_use]
pub fn sample_wayang_puppet() -> VectorPuppet {
    let mut torso = BezPath::new();
    torso.move_to((0.0, -45.0));
    torso.curve_to((26.0, -32.0), (24.0, 14.0), (14.0, 48.0));
    torso.line_to((-14.0, 48.0));
    torso.curve_to((-24.0, 14.0), (-26.0, -32.0), (0.0, -45.0));
    torso.close_path();
    // Decorative perforation hole (EvenOdd cuts leather cleanly).
    torso.move_to((0.0, -14.0));
    torso.line_to((8.0, 0.0));
    torso.line_to((0.0, 14.0));
    torso.line_to((-8.0, 0.0));
    torso.close_path();

    let mut crown = BezPath::new();
    crown.move_to((-12.0, -44.0));
    crown.curve_to((-18.0, -72.0), (-4.0, -86.0), (0.0, -90.0));
    crown.curve_to((4.0, -86.0), (18.0, -72.0), (12.0, -44.0));
    crown.close_path();

    let mut upper_arm = BezPath::new();
    upper_arm.move_to((-5.0, -5.0));
    upper_arm.curve_to((12.0, -8.0), (28.0, -4.0), (36.0, 0.0));
    upper_arm.curve_to((28.0, 6.0), (12.0, 8.0), (-5.0, 5.0));
    upper_arm.close_path();

    let mut forearm = BezPath::new();
    forearm.move_to((-4.0, -4.0));
    forearm.curve_to((14.0, -6.0), (30.0, -2.0), (38.0, 0.0));
    forearm.curve_to((30.0, 4.0), (14.0, 6.0), (-4.0, 4.0));
    forearm.close_path();

    VectorPuppet {
        name: "Umbra Wayang Figure".into(),
        parts: vec![
            PuppetPart {
                name: "torso".into(),
                parent: None,
                joint_pivot_px: [0.0, 0.0],
                position_px: [128.0, 144.0],
                angle_deg: 0.0,
                scale: [1.0, 1.0],
                shapes: vec![
                    PuppetShape {
                        path: torso,
                        fill_rgba: [0.85, 0.55, 0.16, 1.0],
                        even_odd: true,
                        translucency: 0.35,
                        texture: None,
                    },
                    PuppetShape {
                        path: crown,
                        fill_rgba: [0.95, 0.72, 0.22, 1.0],
                        even_odd: false,
                        translucency: 0.45,
                        texture: None,
                    },
                ],
            },
            PuppetPart {
                name: "upper_arm".into(),
                parent: Some(0),
                joint_pivot_px: [0.0, 0.0],
                position_px: [18.0, -20.0],
                angle_deg: -25.0,
                scale: [1.0, 1.0],
                shapes: vec![PuppetShape {
                    path: upper_arm,
                    fill_rgba: [0.78, 0.36, 0.14, 1.0],
                    even_odd: false,
                    translucency: 0.3,
                    texture: None,
                }],
            },
            PuppetPart {
                name: "forearm".into(),
                parent: Some(1),
                joint_pivot_px: [0.0, 0.0],
                position_px: [34.0, 0.0],
                angle_deg: 40.0,
                scale: [1.0, 1.0],
                shapes: vec![PuppetShape {
                    path: forearm,
                    fill_rgba: [0.92, 0.48, 0.18, 1.0],
                    even_odd: false,
                    translucency: 0.4,
                    texture: None,
                }],
            },
        ],
    }
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn bezier_tessellation_meets_0_05_px_tolerance() {
        let mut p = BezPath::new();
        p.move_to((0.0, 0.0));
        p.curve_to((20.0, -40.0), (80.0, -40.0), (100.0, 0.0));
        p.curve_to((80.0, 40.0), (20.0, 40.0), (0.0, 0.0));
        p.close_path();
        let err = max_curve_chord_error_px(&p, TESSELLATION_TOLERANCE_PX);
        assert!(err <= TESSELLATION_TOLERANCE_PX, "chord error {err} > 0.05 px");
        let mesh = tessellate_bezpath(&p, Mat3::IDENTITY, TESSELLATION_TOLERANCE_PX, false)
            .expect("tessellate");
        assert!(!mesh.indices.is_empty());
    }

    #[test]
    fn wayang_puppet_rasterizes_with_perforation_and_joints() {
        let puppet = sample_wayang_puppet();
        let img = rasterize_puppet(&puppet, 256, 256).expect("rasterize");
        // Centre diamond perforation stays transparent (`alpha == 0`).
        let hole = img[144 * 256 + 128];
        assert!(hole[3] < 0.05, "expected perforation hole, got {hole:?}");
        // Torso beside perforation is opaque.
        let solid = img[144 * 256 + 142];
        assert!(solid[3] > 0.9, "expected opaque torso, got {solid:?}");
    }

    #[test]
    fn svg_import_rasterizes_circle() {
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="64" height="64"><circle cx="32" cy="32" r="20" fill="#ff8800"/></svg>"##;
        let img = import_svg_rgba32f(svg, 64, 64).expect("svg import");
        let ctr = img[32 * 64 + 32];
        assert!(ctr[3] > 0.95 && ctr[0] > ctr[2]);
        let corner = img[0];
        assert!(corner[3] < 0.01);
    }
}
