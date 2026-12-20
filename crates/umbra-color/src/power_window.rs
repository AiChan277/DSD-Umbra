//! CPU reference for Color page Power Windows (`SPEC_COLOR_PAGE.md` §8.3, M5-03).
//!
//! Analytic SDFs in normalized frame space `(0..1, y down, aspect-corrected)`,
//! matching `shaders/color/power_window.wgsl` identically.

use umbra_core::color_graph::{PowerWindow, WindowShape};

fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn rot(p: [f32; 2], a: f32) -> [f32; 2] {
    let (s, c) = a.sin_cos();
    [c * p[0] + s * p[1], -s * p[0] + c * p[1]]
}

fn sd_ellipse_approx(p: [f32; 2], r: [f32; 2]) -> f32 {
    let k0 = ((p[0] / r[0]).powi(2) + (p[1] / r[1]).powi(2)).sqrt();
    let k1 = ((p[0] / (r[0] * r[0])).powi(2) + (p[1] / (r[1] * r[1])).powi(2)).sqrt();
    k0 * (k0 - 1.0) / k1.max(1e-6)
}

fn sd_box(p: [f32; 2], b: [f32; 2]) -> f32 {
    let dx = p[0].abs() - b[0];
    let dy = p[1].abs() - b[1];
    let ox = dx.max(0.0);
    let oy = dy.max(0.0);
    (ox * ox + oy * oy).sqrt() + dx.max(dy).min(0.0)
}

fn sd_polygon(p: [f32; 2], poly: &[[f32; 2]]) -> f32 {
    let n = poly.len();
    if n < 3 {
        return 1e6;
    }
    let mut d = (p[0] - poly[0][0]).powi(2) + (p[1] - poly[0][1]).powi(2);
    let mut s = 1.0_f32;
    let mut j = n - 1;
    for i in 0..n {
        let e = [poly[j][0] - poly[i][0], poly[j][1] - poly[i][1]];
        let w = [p[0] - poly[i][0], p[1] - poly[i][1]];
        let ee = e[0] * e[0] + e[1] * e[1];
        let t = if ee > 1e-12 { (w[0] * e[0] + w[1] * e[1]) / ee } else { 0.0 }.clamp(0.0, 1.0);
        let bx = w[0] - e[0] * t;
        let by = w[1] - e[1] * t;
        d = d.min(bx * bx + by * by);
        let c1 = p[1] >= poly[i][1];
        let c2 = p[1] < poly[j][1];
        let c3 = e[0] * w[1] > e[1] * w[0];
        if (c1 && c2 && c3) || (!c1 && !c2 && !c3) {
            s = -s;
        }
        j = i;
    }
    s * d.sqrt()
}

/// Flatten a closed cubic Bezier loop `[(anchor, in_tan, out_tan)]` into aspect-corrected points.
#[must_use]
pub fn flatten_curve(points: &[[[f32; 2]; 3]], aspect: f32, steps: usize) -> Vec<[f32; 2]> {
    let n = points.len();
    if n < 2 {
        return Vec::new();
    }
    let steps = steps.max(4);
    let mut out = Vec::with_capacity(n * steps);
    for i in 0..n {
        let p0 = points[i][0];
        let c0 = points[i][2];
        let c1 = points[(i + 1) % n][1];
        let p1 = points[(i + 1) % n][0];
        for s in 0..steps {
            let t = s as f32 / steps as f32;
            let u = 1.0 - t;
            let x = u * u * u * p0[0]
                + 3.0 * u * u * t * c0[0]
                + 3.0 * u * t * t * c1[0]
                + t * t * t * p1[0];
            let y = u * u * u * p0[1]
                + 3.0 * u * u * t * c0[1]
                + 3.0 * u * t * t * c1[1]
                + t * t * t * p1[1];
            out.push([x * aspect, y]);
        }
    }
    out
}

/// Packed `(uniform[12], poly_points)` matching `shaders/color/power_window.wgsl`.
#[must_use]
pub fn pack_window_gpu(win: &PowerWindow, aspect: f32) -> ([f32; 12], Vec<[f32; 2]>) {
    let inv = f32::from(win.invert);
    let op = win.opacity.clamp(0.0, 1.0);
    match &win.shape {
        WindowShape::Circle { center, size, rotate_deg, soft_inside, soft_outside } => (
            [
                0.0,
                inv,
                0.0,
                aspect,
                center[0],
                center[1],
                size[0],
                size[1],
                rotate_deg.to_radians(),
                *soft_inside,
                *soft_outside,
                op,
            ],
            vec![[0.0, 0.0]],
        ),
        WindowShape::Linear { center, size, rotate_deg, soft } => {
            let avg_soft = (soft[0] + soft[1] + soft[2] + soft[3]) * 0.25;
            (
                [
                    1.0,
                    inv,
                    0.0,
                    aspect,
                    center[0],
                    center[1],
                    size[0],
                    size[1],
                    rotate_deg.to_radians(),
                    avg_soft * 0.5,
                    avg_soft * 0.5,
                    op,
                ],
                vec![[0.0, 0.0]],
            )
        }
        WindowShape::Polygon { points, soft_inside, soft_outside } => {
            let poly: Vec<[f32; 2]> = points.iter().map(|p| [p[0] * aspect, p[1]]).collect();
            let count = poly.len() as f32;
            let buf = if poly.is_empty() { vec![[0.0, 0.0]] } else { poly };
            (
                [2.0, inv, count, aspect, 0.5, 0.5, 0.5, 0.5, 0.0, *soft_inside, *soft_outside, op],
                buf,
            )
        }
        WindowShape::Curve { points, soft_inside, soft_outside } => {
            let poly = flatten_curve(points, aspect, 12);
            let count = poly.len() as f32;
            let buf = if poly.is_empty() { vec![[0.0, 0.0]] } else { poly };
            (
                [3.0, inv, count, aspect, 0.5, 0.5, 0.5, 0.5, 0.0, *soft_inside, *soft_outside, op],
                buf,
            )
        }
        WindowShape::Gradient { origin, angle_deg, softness } => (
            [
                4.0,
                inv,
                0.0,
                aspect,
                origin[0],
                origin[1],
                0.5,
                0.5,
                angle_deg.to_radians(),
                *softness * 0.5,
                *softness * 0.5,
                op,
            ],
            vec![[0.0, 0.0]],
        ),
    }
}

/// Evaluate one packed window matte at normalized pixel center `uv`.
#[must_use]
pub fn eval_packed_pixel(uv: [f32; 2], u: &[f32; 12], poly: &[[f32; 2]]) -> f32 {
    let shape = u[0] as i32;
    let aspect = u[3];
    let mut p = [(uv[0] - u[4]) * aspect, uv[1] - u[5]];
    p = rot(p, u[8]);
    let d = if shape == 0 {
        sd_ellipse_approx(p, [u[6].max(1e-4), u[7].max(1e-4)])
    } else if shape == 1 {
        sd_box(p, [u[6].max(1e-4), u[7].max(1e-4)])
    } else if shape == 4 {
        -p[1]
    } else {
        sd_polygon([uv[0] * aspect, uv[1]], poly)
    };
    let si = u[9].max(1e-5);
    let so = u[10].max(1e-5);
    let mut m = 1.0 - smoothstep(-si, so, d);
    if u[1] > 0.5 {
        m = 1.0 - m;
    }
    m * u[11]
}

/// Combine all enabled windows in a node (`max` union, `mask_mode` subtracts) over `w x h`.
#[must_use]
pub fn eval_windows_frame(windows: &[PowerWindow], w: u32, h: u32) -> Vec<f32> {
    let enabled: Vec<_> = windows.iter().filter(|win| win.enabled).collect();
    if enabled.is_empty() {
        return vec![1.0_f32; (w * h) as usize];
    }
    let aspect = w as f32 / (h.max(1) as f32);
    let packed: Vec<_> =
        enabled.iter().map(|win| (win.mask_mode, pack_window_gpu(win, aspect))).collect();
    let mut out = vec![0.0_f32; (w * h) as usize];
    let has_add = enabled.iter().any(|win| !win.mask_mode);
    if !has_add {
        out.fill(1.0);
    }
    for y in 0..h {
        let v = (y as f32 + 0.5) / h as f32;
        for x in 0..w {
            let u = (x as f32 + 0.5) / w as f32;
            let idx = (y * w + x) as usize;
            let mut acc = out[idx];
            for (is_mask, (params, poly)) in &packed {
                let m = eval_packed_pixel([u, v], params, poly);
                acc = if *is_mask { (acc * (1.0 - m)).clamp(0.0, 1.0) } else { acc.max(m) };
            }
            out[idx] = acc;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk(shape: WindowShape, invert: bool, mask_mode: bool) -> PowerWindow {
        PowerWindow {
            name: "w".into(),
            enabled: true,
            shape,
            opacity: 1.0,
            invert,
            mask_mode,
            track: Vec::new(),
        }
    }

    #[test]
    fn analytic_sdf_shapes_and_mask_mode() {
        let circle = mk(
            WindowShape::Circle {
                center: [0.5, 0.5],
                size: [0.2, 0.2],
                rotate_deg: 0.0,
                soft_inside: 0.01,
                soft_outside: 0.01,
            },
            false,
            false,
        );
        let m = eval_windows_frame(std::slice::from_ref(&circle), 64, 64);
        assert!(m[32 * 64 + 32] > 0.99);
        assert!(m[0] < 0.01);

        let inv = mk(circle.shape.clone(), true, false);
        let mi = eval_windows_frame(&[inv], 64, 64);
        assert!(mi[32 * 64 + 32] < 0.01 && mi[0] > 0.99);

        let hole = mk(
            WindowShape::Linear {
                center: [0.5, 0.5],
                size: [0.08, 0.08],
                rotate_deg: 0.0,
                soft: [0.0; 4],
            },
            false,
            true,
        );
        let mc = eval_windows_frame(&[circle, hole], 64, 64);
        assert!(mc[32 * 64 + 32] < 0.01);
        assert!(mc[32 * 64 + 24] > 0.99);

        let grad = mk(
            WindowShape::Gradient { origin: [0.5, 0.5], angle_deg: 0.0, softness: 0.2 },
            false,
            false,
        );
        let mg = eval_windows_frame(&[grad], 32, 32);
        assert!(mg[30 * 32 + 16] > 0.99 && mg[2 * 32 + 16] < 0.01);
    }
}
