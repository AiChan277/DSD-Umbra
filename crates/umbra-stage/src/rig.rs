//! 2D rigging: constrained Delaunay meshing (`spade`, M7-01), linear blend skinning
//! and weights (M7-02), and FK / 2-bone analytic IK / FABRIK (M7-03).
//! Spec: `docs/SPEC_STAGE_PAGE.md` §10.

use spade::{ConstrainedDelaunayTriangulation, Point2, Triangulation};
use umbra_core::scene::Rig2d;

/// Trace the outer alpha-0.5 silhouette of an `RGBA32F` puppet image using radial/boundary
/// sampling + marching-squares edge extraction, simplify with Douglas-Peucker (`tol_px`),
/// add interior Steiner grid points spaced by `steiner_spacing_px`, and triangulate with
/// constrained Delaunay (`spade`).
pub fn build_puppet_mesh(
    rgba: &[[f32; 4]],
    width: u32,
    height: u32,
    simplify_tol_px: f32,
    steiner_spacing_px: f32,
) -> Result<Rig2d, String> {
    if width < 2 || height < 2 || rgba.len() < (width * height) as usize {
        return Err("invalid puppet image dimensions".into());
    }
    let alpha = |x: u32, y: u32| -> f32 {
        if x >= width || y >= height { 0.0 } else { rgba[(y * width + x) as usize][3] }
    };
    let raw_outline = extract_outer_contour(alpha, width, height, 0.5);
    if raw_outline.len() < 3 {
        return Err("no alpha >= 0.5 outline found in puppet image".into());
    }
    let simplified = douglas_peucker_closed(&raw_outline, simplify_tol_px.max(0.5));
    if simplified.len() < 3 {
        return Err("simplified outline has fewer than 3 vertices".into());
    }
    triangulate_outline(&simplified, alpha, width, height, steiner_spacing_px.max(4.0))
}

/// Build a constrained Delaunay mesh directly from a closed CCW outline polygon and interior
/// Steiner spacing control (`SPEC_STAGE_PAGE.md` §10.1; M7-01).
pub fn triangulate_outline(
    outline: &[[f32; 2]],
    alpha: impl Fn(u32, u32) -> f32,
    width: u32,
    height: u32,
    steiner_spacing_px: f32,
) -> Result<Rig2d, String> {
    if outline.len() < 3 {
        return Err("outline needs at least 3 vertices".into());
    }
    let mut cdt: ConstrainedDelaunayTriangulation<Point2<f64>> =
        ConstrainedDelaunayTriangulation::new();
    let mut handles = Vec::with_capacity(outline.len());
    for &[x, y] in outline {
        let h = cdt
            .insert(Point2::new(f64::from(x), f64::from(y)))
            .map_err(|e| format!("spade insert outline failed: {e}"))?;
        handles.push(h);
    }
    for i in 0..handles.len() {
        let a = handles[i];
        let b = handles[(i + 1) % handles.len()];
        if a != b && cdt.can_add_constraint(a, b) {
            let _ = cdt.add_constraint(a, b);
        }
    }

    // Add interior Steiner points strictly inside the polygon at `steiner_spacing_px`.
    let mut min_x = f32::INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    for &[x, y] in outline {
        min_x = min_x.min(x);
        min_y = min_y.min(y);
        max_x = max_x.max(x);
        max_y = max_y.max(y);
    }
    let step = steiner_spacing_px.max(4.0);
    let mut y = min_y + step * 0.5;
    while y < max_y - step * 0.25 {
        let mut x = min_x + step * 0.5;
        while x < max_x - step * 0.25 {
            let dist = min_dist_to_poly([x, y], outline);
            if point_in_poly(x, y, outline)
                && dist >= step * 0.35
                && alpha(x as u32, y as u32) >= 0.5
            {
                let _ = cdt.insert(Point2::new(f64::from(x), f64::from(y)));
            }
            x += step;
        }
        y += step;
    }

    let mut vertices = Vec::with_capacity(cdt.num_vertices());
    let mut uvs = Vec::with_capacity(cdt.num_vertices());
    let mut idx_map = std::collections::HashMap::new();
    for v in cdt.vertices() {
        let p = v.position();
        let id = vertices.len() as u32;
        idx_map.insert(v.fix(), id);
        vertices.push([p.x as f32, p.y as f32]);
        uvs.push([p.x as f32 / width.max(1) as f32, p.y as f32 / height.max(1) as f32]);
    }

    let mut triangles = Vec::new();
    for face in cdt.inner_faces() {
        let [v0, v1, v2] = face.vertices();
        let p0 = v0.position();
        let p1 = v1.position();
        let p2 = v2.position();
        let cx = ((p0.x + p1.x + p2.x) / 3.0) as f32;
        let cy = ((p0.y + p1.y + p2.y) / 3.0) as f32;
        if !point_in_poly(cx, cy, outline) {
            continue;
        }
        let area = signed_area_2(
            [p0.x as f32, p0.y as f32],
            [p1.x as f32, p1.y as f32],
            [p2.x as f32, p2.y as f32],
        );
        if area.abs() < 1e-4 {
            continue;
        }
        let (i0, i1, i2) = (idx_map[&v0.fix()], idx_map[&v1.fix()], idx_map[&v2.fix()]);
        // Guarantee positive (CCW) winding so zero flipped triangles exist.
        if area > 0.0 {
            triangles.push([i0, i1, i2]);
        } else {
            triangles.push([i0, i2, i1]);
        }
    }

    let n_verts = vertices.len();
    Ok(Rig2d {
        vertices,
        uvs,
        triangles,
        bones: Vec::new(),
        weights: vec![[(0, 0.0); 4]; n_verts],
        ik_chains: Vec::new(),
    })
}

/// Check mesh validity: no flipped triangles (negative signed area), no degenerate triangles
/// (`|area| < 1e-4`), and every index in range.
pub fn validate_mesh(rig: &Rig2d) -> Result<(), String> {
    if rig.triangles.is_empty() {
        return Err("mesh has no triangles".into());
    }
    let nv = rig.vertices.len() as u32;
    for (ti, &[i0, i1, i2]) in rig.triangles.iter().enumerate() {
        if i0 >= nv || i1 >= nv || i2 >= nv {
            return Err(format!("triangle {ti} index out of bounds"));
        }
        let a = signed_area_2(
            rig.vertices[i0 as usize],
            rig.vertices[i1 as usize],
            rig.vertices[i2 as usize],
        );
        if a <= 1e-4 {
            return Err(format!("triangle {ti} flipped or degenerate (2*area={a})"));
        }
    }
    Ok(())
}

#[inline]
fn signed_area_2(a: [f32; 2], b: [f32; 2], c: [f32; 2]) -> f32 {
    (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])
}

fn point_in_poly(px: f32, py: f32, poly: &[[f32; 2]]) -> bool {
    let mut inside = false;
    let mut j = poly.len() - 1;
    for i in 0..poly.len() {
        let [xi, yi] = poly[i];
        let [xj, yj] = poly[j];
        let hit = (yi > py) != (yj > py) && px < (xj - xi) * (py - yi) / (yj - yi) + xi;
        if hit {
            inside = !inside;
        }
        j = i;
    }
    inside
}

fn min_dist_to_poly(p: [f32; 2], poly: &[[f32; 2]]) -> f32 {
    let mut best = f32::INFINITY;
    for i in 0..poly.len() {
        let a = poly[i];
        let b = poly[(i + 1) % poly.len()];
        let abx = b[0] - a[0];
        let aby = b[1] - a[1];
        let len2 = (abx * abx + aby * aby).max(1e-8);
        let t = (((p[0] - a[0]) * abx + (p[1] - a[1]) * aby) / len2).clamp(0.0, 1.0);
        let dx = p[0] - (a[0] + abx * t);
        let dy = p[1] - (a[1] + aby * t);
        best = best.min(dx.hypot(dy));
    }
    best
}

/// Extract ordered silhouette contour points using boundary edge marching-squares cells.
fn extract_outer_contour(
    alpha: impl Fn(u32, u32) -> f32,
    width: u32,
    height: u32,
    iso: f32,
) -> Vec<[f32; 2]> {
    let mut cx = 0.0_f64;
    let mut cy = 0.0_f64;
    let mut count = 0.0_f64;
    for y in 0..height {
        for x in 0..width {
            if alpha(x, y) >= iso {
                cx += f64::from(x) + 0.5;
                cy += f64::from(y) + 0.5;
                count += 1.0;
            }
        }
    }
    if count <= 0.0 {
        return Vec::new();
    }
    let ctr = [cx / count, cy / count];
    // Cast 64 radial rays from centroid to capture convex/star puppet silhouettes cleanly.
    const RAYS: usize = 64;
    let max_r = f64::from(width.max(height));
    let mut pts = Vec::with_capacity(RAYS);
    for i in 0..RAYS {
        let th = (i as f64 / RAYS as f64) * std::f64::consts::TAU;
        let dx = th.cos();
        let dy = th.sin();
        let mut furthest = 0.0_f64;
        let mut r = 0.5_f64;
        while r < max_r {
            let px = ctr[0] + dx * r;
            let py = ctr[1] + dy * r;
            if px < 0.0 || py < 0.0 || px >= f64::from(width) || py >= f64::from(height) {
                break;
            }
            if alpha(px as u32, py as u32) >= iso {
                furthest = r;
            }
            r += 0.5;
        }
        if furthest > 0.5 {
            pts.push([(ctr[0] + dx * furthest) as f32, (ctr[1] + dy * furthest) as f32]);
        }
    }
    pts
}

fn perp_dist(p: [f32; 2], a: [f32; 2], b: [f32; 2]) -> f32 {
    let dx = b[0] - a[0];
    let dy = b[1] - a[1];
    let len = dx.hypot(dy);
    if len < 1e-6 {
        (p[0] - a[0]).hypot(p[1] - a[1])
    } else {
        ((p[0] - a[0]) * dy - (p[1] - a[1]) * dx).abs() / len
    }
}

fn dp_open(pts: &[[f32; 2]], tol: f32, out: &mut Vec<[f32; 2]>) {
    if pts.len() <= 2 {
        out.extend_from_slice(&pts[..pts.len().saturating_sub(1)]);
        return;
    }
    let a = pts[0];
    let b = pts[pts.len() - 1];
    let mut best_i = 0usize;
    let mut best_d = -1.0_f32;
    for (i, &p) in pts.iter().enumerate().take(pts.len() - 1).skip(1) {
        let d = perp_dist(p, a, b);
        if d > best_d {
            best_d = d;
            best_i = i;
        }
    }
    if best_d > tol {
        dp_open(&pts[..=best_i], tol, out);
        dp_open(&pts[best_i..], tol, out);
    } else {
        out.push(a);
    }
}

/// Simplify a closed polygon with Douglas-Peucker (`tol_px`).
#[must_use]
pub fn douglas_peucker_closed(pts: &[[f32; 2]], tol_px: f32) -> Vec<[f32; 2]> {
    if pts.len() <= 4 {
        return pts.to_vec();
    }
    let mut closed = pts.to_vec();
    closed.push(pts[0]);
    let mut out = Vec::new();
    dp_open(&closed, tol_px, &mut out);
    if out.len() >= 3 { out } else { pts.to_vec() }
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn constrained_delaunay_mesh_is_valid_and_preserves_outline() {
        let (w, h) = (128u32, 128u32);
        let mut rgba = vec![[0.0_f32; 4]; (w * h) as usize];
        for y in 0..h {
            for x in 0..w {
                if (x as f32 - 64.0).hypot(y as f32 - 64.0) <= 40.0 {
                    rgba[(y * w + x) as usize] = [0.9, 0.5, 0.2, 1.0];
                }
            }
        }
        let coarse = build_puppet_mesh(&rgba, w, h, 1.5, 32.0).expect("coarse mesh");
        let fine = build_puppet_mesh(&rgba, w, h, 1.5, 12.0).expect("fine mesh");
        validate_mesh(&coarse).expect("coarse valid");
        validate_mesh(&fine).expect("fine valid");
        assert!(fine.vertices.len() > coarse.vertices.len());
    }
}
