//! CPU reference of `shaders/compositing/transition.wgsl` (EMAD 4.4, M3-08): combines the
//! premultiplied layers of the outgoing and incoming clips into one layer.

use umbra_core::timeline::Transition;

use crate::render_ref::RenderError;

/// Uniform of the transition pass: `[mode, progress, opacity out, opacity in]`,
/// `[dir x, dir y (down), softness, 0]`, premultiplied dip colour.
pub fn params(
    kind: &Transition,
    progress: f32,
    op: (f32, f32),
) -> Result<[[f32; 4]; 3], RenderError> {
    let dir = |deg: f32| {
        let (s, c) = deg.to_radians().sin_cos();
        // +Y up in the Inspector, y down in pixels.
        [c, -s]
    };
    let (mode, d, soft, col) = match kind {
        Transition::CrossDissolve => (0.0, [1.0, 0.0], 0.0, [0.0; 4]),
        Transition::DipToColor { rgba } => (
            1.0,
            [1.0, 0.0],
            0.0,
            [rgba[0] * rgba[3], rgba[1] * rgba[3], rgba[2] * rgba[3], rgba[3]],
        ),
        Transition::Wipe { angle_deg, softness } => {
            (2.0, dir(*angle_deg), softness.max(0.0), [0.0; 4])
        }
        Transition::Push { angle_deg } => (3.0, dir(*angle_deg), 0.0, [0.0; 4]),
        Transition::Slide { angle_deg } => (4.0, dir(*angle_deg), 0.0, [0.0; 4]),
        Transition::Iris { softness } => (5.0, [1.0, 0.0], softness.max(0.0), [0.0; 4]),
        Transition::CustomWgsl { name } => {
            return Err(RenderError::Unsupported(format!("custom WGSL transition {name} (M6-09)")));
        }
    };
    Ok([[mode, progress, op.0, op.1], [d[0], d[1], soft, 0.0], col])
}

fn mix(a: [f32; 4], b: [f32; 4], t: f32) -> [f32; 4] {
    [0, 1, 2, 3].map(|i| a[i] * (1.0 - t) + b[i] * t)
}

fn scale(a: [f32; 4], k: f32) -> [f32; 4] {
    a.map(|c| c * k)
}

fn edge(t: f32, p: f32, soft: f32) -> f32 {
    if soft > 0.0 {
        ((p * (1.0 + soft) - t) / soft).clamp(0.0, 1.0)
    } else {
        f32::from(u8::from(t < p))
    }
}

/// Combine layers `a` (outgoing) and `b` (incoming) of `w` x `h` pixels.
#[must_use]
pub fn combine(
    u: &[[f32; 4]; 3],
    a: &[[f32; 4]],
    b: &[[f32; 4]],
    (w, h): (u32, u32),
) -> Vec<[f32; 4]> {
    let [pa, pd, col] = *u;
    let (mode, p, op_a, op_b) = (pa[0] as i32, pa[1], pa[2], pa[3]);
    let (dx, dy, soft) = (pd[0], pd[1], pd[2]);
    let (wf, hf) = (w as f32, h as f32);
    let at = |img: &[[f32; 4]], x: i64, y: i64| {
        if x < 0 || y < 0 || x >= i64::from(w) || y >= i64::from(h) {
            [0.0; 4]
        } else {
            img[(y as usize) * w as usize + x as usize]
        }
    };
    let (fx, fy) = ((wf * dx + 0.5).floor(), (hf * dy + 0.5).floor());
    let (sx, sy) = ((p * fx + 0.5).floor(), (p * fy + 0.5).floor());
    let mut out = Vec::with_capacity((w * h) as usize);
    for y in 0..i64::from(h) {
        for x in 0..i64::from(w) {
            let o = if mode == 3 || mode == 4 {
                let bb = scale(at(b, x - (sx - fx) as i64, y - (sy - fy) as i64), op_b);
                if mode == 3 {
                    let aa = scale(at(a, x - sx as i64, y - sy as i64), op_a);
                    [0, 1, 2, 3].map(|i| aa[i] + bb[i])
                } else {
                    let aa = scale(at(a, x, y), op_a * (1.0 - bb[3]));
                    [0, 1, 2, 3].map(|i| bb[i] + aa[i])
                }
            } else {
                let aa = scale(at(a, x, y), op_a);
                let bb = scale(at(b, x, y), op_b);
                let (u, v) = ((x as f32 + 0.5) / wf, (y as f32 + 0.5) / hf);
                match mode {
                    1 if p < 0.5 => mix(aa, col, 2.0 * p),
                    1 => mix(col, bb, 2.0 * p - 1.0),
                    2 => {
                        let hh = 0.5 * (dx.abs() + dy.abs());
                        let t = ((u - 0.5) * dx + (v - 0.5) * dy + hh) / (2.0 * hh);
                        mix(aa, bb, edge(t, p, soft))
                    }
                    5 => {
                        let (cx, cy) = (0.5 * wf, 0.5 * hf);
                        let t = ((x as f32 + 0.5 - cx).hypot(y as f32 + 0.5 - cy)) / cx.hypot(cy);
                        mix(aa, bb, edge(t, p, soft))
                    }
                    _ => mix(aa, bb, p),
                }
            };
            out.push(o);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const RED: [f32; 4] = [1.0, 0.0, 0.0, 1.0];
    const BLUE: [f32; 4] = [0.0, 0.0, 1.0, 1.0];

    fn run(kind: &Transition, p: f32) -> Result<Vec<[f32; 4]>, RenderError> {
        let a = vec![RED; 16 * 8];
        let b = vec![BLUE; 16 * 8];
        Ok(combine(&params(kind, p, (1.0, 1.0))?, &a, &b, (16, 8)))
    }

    #[test]
    fn endpoints_show_one_clip_and_midpoints_are_documented() -> Result<(), RenderError> {
        let all = [
            Transition::CrossDissolve,
            Transition::DipToColor { rgba: [0.0, 0.0, 0.0, 1.0] },
            Transition::Wipe { angle_deg: 0.0, softness: 0.1 },
            Transition::Push { angle_deg: 0.0 },
            Transition::Slide { angle_deg: 90.0 },
            Transition::Iris { softness: 0.0 },
        ];
        for k in &all {
            assert!(run(k, 0.0)?.iter().all(|&px| px == RED), "{k:?} at 0");
            assert!(run(k, 1.0)?.iter().all(|&px| px == BLUE), "{k:?} at 1");
        }
        let m = run(&all[0], 0.5)?;
        assert!((m[0][0] - 0.5).abs() < 1e-6 && (m[0][2] - 0.5).abs() < 1e-6);
        assert_eq!(run(&all[1], 0.5)?[0], [0.0, 0.0, 0.0, 1.0]);
        // Wipe from the left: left half incoming, right half outgoing at 0.5 (soft edge between).
        let wipe = run(&Transition::Wipe { angle_deg: 0.0, softness: 0.0 }, 0.5)?;
        assert_eq!((wipe[0], wipe[15]), (BLUE, RED));
        // Push right by half the frame: column 0..8 incoming, 8..16 outgoing.
        let push = run(&all[3], 0.5)?;
        assert_eq!((push[7], push[8]), (BLUE, RED));
        // Slide up (90 deg): the incoming clip enters from the bottom.
        let slide = run(&all[4], 0.5)?;
        assert_eq!((slide[0], slide[16 * 7]), (RED, BLUE));
        Ok(())
    }
}
