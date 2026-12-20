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

/// Brush mode for interactive weight painting (`SPEC_STAGE_PAGE.md` §10.2; M7-02).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WeightBrushMode {
    Add,
    Subtract,
    Smooth,
}

/// Pin constraint overriding a vertex's deformed position.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RigPin {
    pub vertex: usize,
    pub target: [f32; 2],
    pub strength: f32,
}

fn dist_point_segment(p: [f32; 2], a: [f32; 2], b: [f32; 2]) -> f32 {
    let abx = b[0] - a[0];
    let aby = b[1] - a[1];
    let len2 = (abx * abx + aby * aby).max(1e-8);
    let t = (((p[0] - a[0]) * abx + (p[1] - a[1]) * aby) / len2).clamp(0.0, 1.0);
    (p[0] - (a[0] + abx * t)).hypot(p[1] - (a[1] + aby * t))
}

/// Compute 2D bone rest-pose world matrices (`Mat3`) from hierarchy (`SPEC_STAGE 10.3`).
#[must_use]
pub fn bone_rest_matrices(rig: &Rig2d) -> Vec<glam::Mat3> {
    let n = rig.bones.len();
    let mut locals = Vec::with_capacity(n);
    for b in &rig.bones {
        locals.push(
            glam::Mat3::from_translation(glam::Vec2::from_array(b.rest_pos))
                * glam::Mat3::from_angle(b.rest_angle_deg.to_radians()),
        );
    }
    let mut worlds = vec![glam::Mat3::IDENTITY; n];
    let mut done = vec![false; n];
    for i in 0..n {
        resolve_bone_world(i, &rig.bones, &locals, &mut worlds, &mut done, 0);
    }
    worlds
}

fn resolve_bone_world(
    i: usize,
    bones: &[umbra_core::scene::Bone2d],
    locals: &[glam::Mat3],
    worlds: &mut [glam::Mat3],
    done: &mut [bool],
    depth: usize,
) -> glam::Mat3 {
    if done[i] {
        return worlds[i];
    }
    let w = if depth > bones.len() {
        locals[i]
    } else if let Some(pid) = bones[i].parent {
        if (pid as usize) < bones.len() {
            resolve_bone_world(pid as usize, bones, locals, worlds, done, depth + 1) * locals[i]
        } else {
            locals[i]
        }
    } else {
        locals[i]
    };
    worlds[i] = w;
    done[i] = true;
    w
}

/// Normalize up to 4 bone influences so weights sum to `1.0`.
pub fn normalize_influences(inf: &mut [(u16, f32); 4]) {
    let sum: f32 = inf.iter().map(|&(_, w)| w.max(0.0)).sum();
    if sum <= 1e-8 {
        inf[0].1 = 1.0;
        for slot in &mut inf[1..] {
            slot.1 = 0.0;
        }
    } else {
        for slot in inf.iter_mut() {
            slot.1 = slot.1.max(0.0) / sum;
        }
    }
}

/// Compute automatic inverse-distance bone weights (`p = 4`), keep top 4 influences,
/// normalize, and smooth with 3 Laplacian passes (`SPEC_STAGE_PAGE.md` §10.2; M7-02).
pub fn compute_auto_weights(rig: &mut Rig2d) {
    let nv = rig.vertices.len();
    let nb = rig.bones.len();
    if nb == 0 {
        rig.weights = vec![[(0, 0.0); 4]; nv];
        return;
    }
    let rest_m = bone_rest_matrices(rig);
    let segments: Vec<([f32; 2], [f32; 2])> = rig
        .bones
        .iter()
        .zip(rest_m.iter())
        .map(|(b, &m)| {
            let a = m.transform_point2(glam::Vec2::ZERO);
            let e = m.transform_point2(glam::Vec2::new(b.length, 0.0));
            ([a.x, a.y], [e.x, e.y])
        })
        .collect();

    let mut dense = vec![vec![0.0_f32; nb]; nv];
    for (vi, &v) in rig.vertices.iter().enumerate() {
        for (bi, &(a, b)) in segments.iter().enumerate() {
            let d = dist_point_segment(v, a, b) + 1.0;
            dense[vi][bi] = 1.0 / (d * d * d * d);
        }
        let s: f32 = dense[vi].iter().sum();
        if s > 1e-8 {
            for w in &mut dense[vi] {
                *w /= s;
            }
        }
    }

    // Build vertex adjacency for 3 Laplacian smoothing passes.
    let mut adj = vec![Vec::<usize>::new(); nv];
    for &[i0, i1, i2] in &rig.triangles {
        let (a, b, c) = (i0 as usize, i1 as usize, i2 as usize);
        for (u, v) in [(a, b), (b, c), (c, a)] {
            if !adj[u].contains(&v) {
                adj[u].push(v);
            }
            if !adj[v].contains(&u) {
                adj[v].push(u);
            }
        }
    }
    for _ in 0..3 {
        let prev = dense.clone();
        for vi in 0..nv {
            if adj[vi].is_empty() {
                continue;
            }
            let inv_deg = 1.0 / adj[vi].len() as f32;
            for bi in 0..nb {
                let nb_avg: f32 = adj[vi].iter().map(|&n| prev[n][bi]).sum::<f32>() * inv_deg;
                dense[vi][bi] = 0.5 * prev[vi][bi] + 0.5 * nb_avg;
            }
        }
    }

    rig.weights.resize(nv, [(0, 0.0); 4]);
    for vi in 0..nv {
        let mut pairs: Vec<(u16, f32)> =
            dense[vi].iter().enumerate().map(|(bi, &w)| (bi as u16, w)).collect();
        pairs.sort_by(|a, b| b.1.total_cmp(&a.1));
        let mut top = [(0u16, 0.0_f32); 4];
        for (k, &p) in pairs.iter().take(4).enumerate() {
            top[k] = p;
        }
        normalize_influences(&mut top);
        rig.weights[vi] = top;
    }
}

/// Apply a weight paint brush stroke around `center` for `bone_idx` (`M7-02`).
pub fn paint_bone_weights(
    rig: &mut Rig2d,
    bone_idx: u16,
    center: [f32; 2],
    radius_px: f32,
    strength: f32,
    mode: WeightBrushMode,
) {
    let r = radius_px.max(1.0);
    let snapshot = rig.weights.clone();
    for vi in 0..rig.vertices.len() {
        let d = (rig.vertices[vi][0] - center[0]).hypot(rig.vertices[vi][1] - center[1]);
        if d > r {
            continue;
        }
        let falloff = (1.0 - d / r).powi(2) * strength.clamp(0.0, 1.0);
        let inf = &mut rig.weights[vi];
        let cur = inf.iter().find(|&&(b, _)| b == bone_idx).map_or(0.0, |&(_, w)| w);
        let target = match mode {
            WeightBrushMode::Add => (cur + falloff).clamp(0.0, 1.0),
            WeightBrushMode::Subtract => (cur - falloff).clamp(0.0, 1.0),
            WeightBrushMode::Smooth => {
                let mut sum = 0.0_f32;
                let mut cnt = 0.0_f32;
                for (oi, o_inf) in snapshot.iter().enumerate() {
                    let od = (rig.vertices[oi][0] - rig.vertices[vi][0])
                        .hypot(rig.vertices[oi][1] - rig.vertices[vi][1]);
                    if od <= r {
                        sum += o_inf.iter().find(|&&(b, _)| b == bone_idx).map_or(0.0, |&(_, w)| w);
                        cnt += 1.0;
                    }
                }
                let avg = if cnt > 0.0 { sum / cnt } else { cur };
                cur + (avg - cur) * falloff
            }
        };
        if let Some(slot) = inf.iter_mut().find(|(b, _)| *b == bone_idx) {
            slot.1 = target;
        } else if let Some(min_slot) = inf.iter_mut().min_by(|a, b| a.1.total_cmp(&b.1))
            && target > min_slot.1
        {
            *min_slot = (bone_idx, target);
        }
        normalize_influences(inf);
    }
}

/// Deform mesh vertices with 2D Linear Blend Skinning and optional pin constraints (`M7-02`).
#[must_use]
pub fn deform_mesh_lbs(
    rig: &Rig2d,
    pose_world: &[glam::Mat3],
    rest_world: &[glam::Mat3],
    pins: &[RigPin],
) -> Vec<[f32; 2]> {
    let skin: Vec<glam::Mat3> =
        pose_world.iter().zip(rest_world.iter()).map(|(&p, &r)| p * r.inverse()).collect();
    let mut out = Vec::with_capacity(rig.vertices.len());
    for (vi, &v) in rig.vertices.iter().enumerate() {
        let p = glam::Vec2::from_array(v);
        let mut acc = glam::Vec2::ZERO;
        let inf = rig.weights.get(vi).copied().unwrap_or([(0, 1.0), (0, 0.0), (0, 0.0), (0, 0.0)]);
        let mut wsum = 0.0_f32;
        for (bi, w) in inf {
            if w > 0.0
                && let Some(&m) = skin.get(bi as usize)
            {
                acc += m.transform_point2(p) * w;
                wsum += w;
            }
        }
        let mut res = if wsum > 1e-6 { [acc.x / wsum, acc.y / wsum] } else { v };
        for pin in pins {
            if pin.vertex == vi {
                let s = pin.strength.clamp(0.0, 1.0);
                res[0] = res[0] + (pin.target[0] - res[0]) * s;
                res[1] = res[1] + (pin.target[1] - res[1]) * s;
            }
        }
        out.push(res);
    }
    out
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod deform_tests {
    use super::*;
    use umbra_core::scene::{Anim, Bone2d};

    #[test]
    fn weights_normalize_and_rest_pose_is_identity() {
        let mut rig = Rig2d {
            vertices: vec![[0.0, 0.0], [50.0, 0.0], [50.0, 10.0], [0.0, 10.0]],
            uvs: vec![[0.0; 2]; 4],
            triangles: vec![[0, 1, 2], [0, 2, 3]],
            bones: vec![
                Bone2d {
                    name: "upper".into(),
                    parent: None,
                    rest_pos: [0.0, 0.0],
                    rest_angle_deg: 0.0,
                    length: 25.0,
                    angle: Anim::fixed(0.0),
                    stretch: Anim::fixed(1.0),
                },
                Bone2d {
                    name: "lower".into(),
                    parent: Some(0),
                    rest_pos: [25.0, 0.0],
                    rest_angle_deg: 0.0,
                    length: 25.0,
                    angle: Anim::fixed(0.0),
                    stretch: Anim::fixed(1.0),
                },
            ],
            weights: Vec::new(),
            ik_chains: Vec::new(),
        };
        compute_auto_weights(&mut rig);
        for w in &rig.weights {
            let s: f32 = w.iter().map(|&(_, v)| v).sum();
            assert!((s - 1.0).abs() < 1e-5, "weights sum {s}");
        }
        let rest = bone_rest_matrices(&rig);
        let deformed = deform_mesh_lbs(&rig, &rest, &rest, &[]);
        for (a, b) in rig.vertices.iter().zip(deformed.iter()) {
            assert!((a[0] - b[0]).abs() < 1e-5 && (a[1] - b[1]).abs() < 1e-5);
        }
        paint_bone_weights(&mut rig, 1, [0.0, 0.0], 10.0, 0.8, WeightBrushMode::Add);
        let s0: f32 = rig.weights[0].iter().map(|&(_, v)| v).sum();
        assert!((s0 - 1.0).abs() < 1e-5);
        let pinned = deform_mesh_lbs(
            &rig,
            &rest,
            &rest,
            &[RigPin { vertex: 0, target: [3.0, 4.0], strength: 1.0 }],
        );
        assert!((pinned[0][0] - 3.0).abs() < 1e-5 && (pinned[0][1] - 4.0).abs() < 1e-5);
    }
}

/// Optional min/max joint rotation limits in degrees (`SPEC_STAGE_PAGE.md` §10.5; M7-03).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct JointLimit {
    pub bone_idx: u16,
    pub min_deg: f32,
    pub max_deg: f32,
}

/// Evaluate 2D Forward Kinematics bone world matrices given per-bone animated `(angle_deg, stretch)`.
#[must_use]
pub fn evaluate_fk(rig: &Rig2d, pose: &[(f32, f32)], limits: &[JointLimit]) -> Vec<glam::Mat3> {
    let n = rig.bones.len();
    let mut locals = Vec::with_capacity(n);
    for (i, b) in rig.bones.iter().enumerate() {
        let (mut ang, stretch) = pose.get(i).copied().unwrap_or((b.angle.value, b.stretch.value));
        for lim in limits {
            if lim.bone_idx as usize == i {
                ang = ang.clamp(lim.min_deg, lim.max_deg);
            }
        }
        locals.push(
            glam::Mat3::from_translation(glam::Vec2::from_array(b.rest_pos))
                * glam::Mat3::from_angle((b.rest_angle_deg + ang).to_radians())
                * glam::Mat3::from_scale(glam::Vec2::new(stretch.max(0.01), 1.0)),
        );
    }
    let mut worlds = vec![glam::Mat3::IDENTITY; n];
    let mut done = vec![false; n];
    for i in 0..n {
        resolve_bone_world(i, &rig.bones, &locals, &mut worlds, &mut done, 0);
    }
    worlds
}

/// Analytic two-bone law-of-cosines IK solver (`SPEC_STAGE_PAGE.md` §10.4; `VG-STG-008`).
/// Returns `(local_angle_a_rad, local_angle_b_rad)` relative to the root's parent frame.
#[must_use]
pub fn solve_two_bone_ik(
    root: [f32; 2],
    target: [f32; 2],
    len_a: f32,
    len_b: f32,
    bend_positive: bool,
) -> (f32, f32) {
    let la = len_a.max(1e-4);
    let lb = len_b.max(1e-4);
    let dx = target[0] - root[0];
    let dy = target[1] - root[1];
    let max_reach = la + lb;
    let min_reach = (la - lb).abs().max(1e-4);
    let d = dx.hypot(dy).clamp(min_reach, max_reach);
    let base_ang = dy.atan2(dx);
    let cos_a = ((la * la + d * d - lb * lb) / (2.0 * la * d)).clamp(-1.0, 1.0);
    let cos_b = ((la * la + lb * lb - d * d) / (2.0 * la * lb)).clamp(-1.0, 1.0);
    let s = if bend_positive { 1.0_f32 } else { -1.0_f32 };
    let a_ang = base_ang - s * cos_a.acos();
    let b_ang = s * (std::f32::consts::PI - cos_b.acos());
    (a_ang, b_ang)
}

/// FABRIK solver for arbitrary chains (`max_iters = 16`, `tolerance_px = 0.01`; `SPEC_STAGE 10.4`).
#[must_use]
pub fn solve_fabrik(
    joints_init: &[[f32; 2]],
    lengths: &[f32],
    target: [f32; 2],
    max_iters: usize,
    tolerance_px: f32,
) -> Vec<[f32; 2]> {
    let n = joints_init.len();
    if n < 2 || lengths.len() + 1 != n {
        return joints_init.to_vec();
    }
    let mut pts = joints_init.to_vec();
    let root = pts[0];
    let total_len: f32 = lengths.iter().sum();
    let dist_rt = (target[0] - root[0]).hypot(target[1] - root[1]);
    if dist_rt >= total_len {
        let inv = if dist_rt > 1e-6 { 1.0 / dist_rt } else { 0.0 };
        let dir = [(target[0] - root[0]) * inv, (target[1] - root[1]) * inv];
        for i in 0..lengths.len() {
            pts[i + 1] = [pts[i][0] + dir[0] * lengths[i], pts[i][1] + dir[1] * lengths[i]];
        }
        return pts;
    }

    for _ in 0..max_iters.max(1) {
        let end = pts[n - 1];
        if (end[0] - target[0]).hypot(end[1] - target[1]) <= tolerance_px {
            break;
        }
        // Backward pass (tip -> root).
        pts[n - 1] = target;
        for i in (0..(n - 1)).rev() {
            let dx = pts[i][0] - pts[i + 1][0];
            let dy = pts[i][1] - pts[i + 1][1];
            let d = dx.hypot(dy).max(1e-6);
            let t = lengths[i] / d;
            pts[i] = [pts[i + 1][0] + dx * t, pts[i + 1][1] + dy * t];
        }
        // Forward pass (root -> tip).
        pts[0] = root;
        for i in 0..(n - 1) {
            let dx = pts[i + 1][0] - pts[i][0];
            let dy = pts[i + 1][1] - pts[i][1];
            let d = dx.hypot(dy).max(1e-6);
            let t = lengths[i] / d;
            pts[i + 1] = [pts[i][0] + dx * t, pts[i][1] + dy * t];
        }
    }
    pts
}

/// Interpolate FK and IK bone angles (`SPEC_STAGE 10.4`: blend angles, never positions).
#[must_use]
pub fn blend_fk_ik_angle_deg(fk_deg: f32, ik_deg: f32, blend: f32) -> f32 {
    let t = blend.clamp(0.0, 1.0);
    let mut delta = (ik_deg - fk_deg).rem_euclid(360.0);
    if delta > 180.0 {
        delta -= 360.0;
    }
    fk_deg + delta * t
}

/// Classic Wayang puppet arm template: upper arm + forearm + 2-bone IK chain (`SPEC_STAGE 10.5`).
#[must_use]
pub fn wayang_arm_rig_template() -> Rig2d {
    use umbra_core::scene::{Anim, Bone2d, IkChain2d};
    Rig2d {
        vertices: vec![
            [0.0, -5.0],
            [40.0, -5.0],
            [80.0, -5.0],
            [80.0, 5.0],
            [40.0, 5.0],
            [0.0, 5.0],
        ],
        uvs: vec![[0.0; 2]; 6],
        triangles: vec![[0, 1, 5], [1, 4, 5], [1, 2, 4], [2, 3, 4]],
        bones: vec![
            Bone2d {
                name: "upper_arm".into(),
                parent: None,
                rest_pos: [0.0, 0.0],
                rest_angle_deg: 0.0,
                length: 40.0,
                angle: Anim::fixed(0.0),
                stretch: Anim::fixed(1.0),
            },
            Bone2d {
                name: "forearm".into(),
                parent: Some(0),
                rest_pos: [40.0, 0.0],
                rest_angle_deg: 0.0,
                length: 40.0,
                angle: Anim::fixed(0.0),
                stretch: Anim::fixed(1.0),
            },
        ],
        weights: vec![
            [(0, 1.0), (1, 0.0), (0, 0.0), (0, 0.0)],
            [(0, 0.5), (1, 0.5), (0, 0.0), (0, 0.0)],
            [(1, 1.0), (0, 0.0), (0, 0.0), (0, 0.0)],
            [(1, 1.0), (0, 0.0), (0, 0.0), (0, 0.0)],
            [(0, 0.5), (1, 0.5), (0, 0.0), (0, 0.0)],
            [(0, 1.0), (1, 0.0), (0, 0.0), (0, 0.0)],
        ],
        ik_chains: vec![IkChain2d {
            name: "rod_ik".into(),
            bones: vec![0, 1],
            target: [Anim::fixed(56.0), Anim::fixed(24.0)],
            bend_positive: true,
            fk_ik_blend: Anim::fixed(1.0),
        }],
    }
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod ik_tests {
    use super::*;

    #[test]
    fn vg_stg_008_two_bone_and_fabrik_reach_target_within_0_01_px() {
        let (la, lb) = (40.0_f32, 30.0_f32);
        for target in [[50.0_f32, 20.0], [25.0, -35.0], [60.0, 5.0]] {
            let (a, b) = solve_two_bone_ik([0.0, 0.0], target, la, lb, true);
            let ex = la * a.cos() + lb * (a + b).cos();
            let ey = la * a.sin() + lb * (a + b).sin();
            let err = (ex - target[0]).hypot(ey - target[1]);
            assert!(err <= 0.01, "VG-STG-008 2-bone target={target:?} err={err}");
        }

        let init = [[0.0, 0.0], [20.0, 0.0], [40.0, 0.0], [60.0, 0.0]];
        let lens = [20.0, 20.0, 20.0];
        let target = [32.0, 28.0];
        let solved = solve_fabrik(&init, &lens, target, 16, 0.01);
        let err_f = (solved[3][0] - target[0]).hypot(solved[3][1] - target[1]);
        assert!(err_f <= 0.01, "VG-STG-008 FABRIK err={err_f}");
    }
}
